//! One open session or shell on the phone (add-android-app D8): `alacritty_terminal` fed
//! by the host's output frames, with scrollback, and snapshots for Kotlin to draw.
//! Colours stay symbolic for the 16 theme colours and the defaults, so the app's light
//! and dark tokens decide them.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::Column;
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{Config, Term, TermMode};
use alacritty_terminal::vte::ansi::{Color, NamedColor, Processor, StdSyncHandler};
use hq_links::LinkFinder;
use hq_signals::updates::UpdateLimit;

/// Lines of output kept above the screen.
const SCROLLBACK_LINES: usize = 2000;
/// The most wheel reports or arrows one scroll sends, as the desktop's wheel.
const SCROLL_REPORTS: u32 = 10;
/// How long a scroll batch counts as on its way without an answer, in case the answer never
/// comes (fix-phone-scroll-link D5).
const BATCH_STALE: Duration = Duration::from_secs(2);
/// The most drag lines kept waiting for the next batch: one batch, so a drag that outruns the
/// link scrolls in bigger steps and stops one answer after the finger.
const SCROLL_KEPT: i32 = SCROLL_REPORTS as i32;
/// Maximum unanswered scroll batches in flight while output stays under [`SCROLL_OUTPUT_BUDGET`]
/// (fix-phone-scroll-latency D1).
const MAX_IN_FLIGHT: usize = 3;
/// Output budget since the oldest unanswered batch before falling back to one batch at a time
/// (fix-phone-scroll-latency D1).
const SCROLL_OUTPUT_BUDGET: usize = 16 * 1024;

/// A batch of scroll wheel reports or arrows ready to send to the agent.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct OutgoingBatch {
    pub id: u64,
    pub bytes: Vec<u8>,
    /// Number of unanswered batches now in flight, including this one.
    pub depth: usize,
}

/// What a drag on the terminal did (fix-phone-scroll-link D5, fix-phone-scroll-latency D1).
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Dragged {
    /// The phone's own history scrolled.
    Local,
    /// The lines wait for an earlier batch to be answered.
    Waiting,
    /// A batch for the agent to send now.
    Send(OutgoingBatch),
}

#[derive(Debug)]
struct InFlight {
    id: u64,
    sent_at: Instant,
    /// Output bytes received from the agent since this batch was sent.
    output_bytes: usize,
}

/// Drag lines for a full-screen agent: up to [`MAX_IN_FLIGHT`] batches in flight while the
/// agent's output since the oldest unanswered batch stays under [`SCROLL_OUTPUT_BUDGET`], and
/// one at a time otherwise (fix-phone-scroll-latency D1).
#[derive(Debug, Default)]
struct ScrollBatch {
    pending: i32,
    row: u16,
    col: u16,
    next_id: u64,
    /// Unanswered batches, oldest first.
    in_flight: VecDeque<InFlight>,
}

impl ScrollBatch {
    fn add(&mut self, lines: i32, row: u16, col: u16) {
        self.pending = self
            .pending
            .saturating_add(lines)
            .clamp(-SCROLL_KEPT, SCROLL_KEPT);
        self.row = row;
        self.col = col;
    }

    fn observe_output(&mut self, bytes: usize) {
        for batch in &mut self.in_flight {
            batch.output_bytes = batch.output_bytes.saturating_add(bytes);
        }
    }

    fn prune_stale(&mut self, now: Instant) {
        while self
            .in_flight
            .front()
            .is_some_and(|batch| now.duration_since(batch.sent_at) >= BATCH_STALE)
        {
            self.in_flight.pop_front();
        }
    }

    /// The lines to send now, if within the in-flight depth and output budget.
    fn take(&mut self, now: Instant) -> Option<(u64, i32, u16, u16, usize)> {
        self.prune_stale(now);
        if self.pending == 0 {
            return None;
        }
        let allowed = match self.in_flight.front() {
            None => true,
            Some(oldest) => {
                self.in_flight.len() < MAX_IN_FLIGHT && oldest.output_bytes < SCROLL_OUTPUT_BUDGET
            }
        };
        if !allowed {
            return None;
        }
        let most = SCROLL_REPORTS as i32;
        let lines = self.pending.clamp(-most, most);
        self.pending -= lines;
        self.next_id = self.next_id.wrapping_add(1);
        let id = self.next_id;
        self.in_flight.push_back(InFlight {
            id,
            sent_at: now,
            output_bytes: 0,
        });
        let depth = self.in_flight.len();
        Some((id, lines, self.row, self.col, depth))
    }

    /// Records the answer to batch `id`; ignores stale or already-expired ids. Returns the
    /// round-trip duration for link timing stats (D4).
    fn answered(&mut self, id: u64, now: Instant) -> Option<Duration> {
        let pos = self.in_flight.iter().position(|batch| batch.id == id)?;
        let batch = self.in_flight.remove(pos)?;
        Some(now.duration_since(batch.sent_at))
    }
}

/// A colour as the app resolves it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum Paint {
    Foreground,
    Background,
    /// One of the theme's 16 colours (0-7 normal, 8-15 bright).
    Ansi {
        index: u8,
    },
    /// A colour the agent gave exactly, or one of the 240 fixed colours: `0xRRGGBB`.
    Rgb {
        rgb: u32,
    },
}

/// A run of cells with one style, starting at `col`, `cells` wide.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct Span {
    pub col: u16,
    pub cells: u16,
    pub text: String,
    pub fg: Paint,
    pub bg: Paint,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub dim: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct Screen {
    pub cols: u16,
    pub rows: u16,
    /// The visible lines, top first.
    pub lines: Vec<Vec<Span>>,
    pub cursor_row: u16,
    pub cursor_col: u16,
    /// False while the agent hides the cursor or the view is scrolled back.
    pub cursor_visible: bool,
    /// How many lines the view is scrolled back. 0 follows the output.
    pub scrolled_back: u32,
    /// Lines of history above the screen.
    pub history: u32,
}

/// Keys of the key row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum Key {
    One,
    Two,
    Three,
    Escape,
    ShiftTab,
    Up,
    Down,
    Left,
    Right,
    Tab,
    CtrlC,
    CtrlD,
    Enter,
}

#[derive(Clone, Copy)]
struct Size {
    cols: usize,
    rows: usize,
}

impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.rows
    }

    fn screen_lines(&self) -> usize {
        self.rows
    }

    fn columns(&self) -> usize {
        self.cols
    }
}

/// Collects what the terminal owes the agent (device attributes, cursor position), sent
/// back as input like any terminal's replies.
#[derive(Clone)]
struct Replies(Arc<Mutex<Vec<u8>>>);

impl EventListener for Replies {
    fn send_event(&self, event: Event) {
        if let Event::PtyWrite(text) = event {
            self.0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .extend_from_slice(text.as_bytes());
        }
    }
}

pub(crate) struct Terminal {
    term: Term<Replies>,
    processor: Processor<StdSyncHandler>,
    replies: Arc<Mutex<Vec<u8>>>,
    size: Size,
    links: LinkFinder,
    batch: ScrollBatch,
    update: UpdateLimit,
}

impl Terminal {
    pub fn new(cols: u16, rows: u16) -> Terminal {
        let size = Size {
            cols: usize::from(cols.max(1)),
            rows: usize::from(rows.max(1)),
        };
        let replies = Arc::new(Mutex::new(Vec::new()));
        let config = Config {
            scrolling_history: SCROLLBACK_LINES,
            ..Config::default()
        };
        Terminal {
            term: Term::new(config, &size, Replies(Arc::clone(&replies))),
            processor: Processor::new(),
            replies,
            size,
            links: LinkFinder::new(),
            batch: ScrollBatch::default(),
            update: UpdateLimit::default(),
        }
    }

    /// A drag of `lines` at a cell. The phone's own history scrolls at once. For a full-screen
    /// agent the lines join the next batch, which goes when the batch before it was answered.
    pub fn drag(&mut self, lines: i32, row: u16, col: u16, now: Instant) -> Dragged {
        if lines == 0 {
            return Dragged::Waiting;
        }
        if !self.scrolls_agent() {
            self.scroll(lines, row, col);
            return Dragged::Local;
        }
        self.batch.add(lines, row, col);
        self.next_batch(now).map_or(Dragged::Waiting, Dragged::Send)
    }

    /// The computer answered batch `id`: returns the batch's round-trip duration (if it was
    /// still tracked) and the next batch to send if lines were waiting.
    pub fn batch_answered(
        &mut self,
        id: u64,
        now: Instant,
    ) -> (Option<Duration>, Option<OutgoingBatch>) {
        let elapsed = self.batch.answered(id, now);
        (elapsed, self.next_batch(now))
    }

    fn next_batch(&mut self, now: Instant) -> Option<OutgoingBatch> {
        let (id, lines, row, col, depth) = self.batch.take(now)?;
        let bytes = self.scroll(lines, row, col);
        if bytes.is_empty() {
            self.batch.answered(id, now);
            return None;
        }
        Some(OutgoingBatch { id, bytes, depth })
    }

    /// Whether a drag goes to the agent (wheel reports or arrows) rather than the history.
    fn scrolls_agent(&self) -> bool {
        let mode = *self.term.mode();
        (mode.intersects(TermMode::MOUSE_MODE) && mode.contains(TermMode::SGR_MOUSE))
            || mode.contains(TermMode::ALT_SCREEN)
    }

    /// Feeds agent output. Returns the replies the terminal owes the agent.
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<u8> {
        self.batch.observe_output(bytes.len());
        self.processor.advance(&mut self.term, bytes);
        let inside = self.processor.sync_timeout().sync_timeout().is_some();
        self.update.fed(inside, Instant::now());
        self.take_replies()
    }

    /// When an update the agent has not ended must be shown anyway.
    pub fn update_ends(&self) -> Option<Instant> {
        self.update.ends()
    }

    /// Shows such an update once it is due. Returns the replies the terminal owes the agent,
    /// or `None` when nothing was due.
    pub fn end_stale_update(&mut self, now: Instant) -> Option<Vec<u8>> {
        if !self.update.over(now) {
            return None;
        }
        self.processor.stop_sync(&mut self.term);
        Some(self.take_replies())
    }

    fn take_replies(&self) -> Vec<u8> {
        std::mem::take(
            &mut *self
                .replies
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        )
    }

    pub fn resize(&mut self, cols: u16, rows: u16) {
        let size = Size {
            cols: usize::from(cols.max(1)),
            rows: usize::from(rows.max(1)),
        };
        if (size.cols, size.rows) != (self.size.cols, self.size.rows) {
            self.size = size;
            self.term.resize(size);
        }
    }

    pub fn size(&self) -> (u16, u16) {
        (self.size.cols as u16, self.size.rows as u16)
    }

    /// Scrolls by `lines` at the cell `row`, `col`, as the desktop's wheel does
    /// (fix-phone-scroll D1): wheel reports when the agent asked for SGR mouse reports,
    /// arrow keys on the alternate screen, otherwise this terminal's own history. Positive
    /// goes back. Returns the bytes to send to the agent.
    pub fn scroll(&mut self, lines: i32, row: u16, col: u16) -> Vec<u8> {
        if lines == 0 {
            return Vec::new();
        }
        let mode = *self.term.mode();
        let count = lines.unsigned_abs().min(SCROLL_REPORTS) as usize;
        let back = lines > 0;
        if mode.intersects(TermMode::MOUSE_MODE) && mode.contains(TermMode::SGR_MOUSE) {
            let row = usize::from(row).min(self.size.rows - 1) + 1;
            let col = usize::from(col).min(self.size.cols - 1) + 1;
            let button = if back { 64 } else { 65 };
            return format!("\x1b[<{button};{col};{row}M")
                .repeat(count)
                .into_bytes();
        }
        if mode.contains(TermMode::ALT_SCREEN) {
            let key = if back { Key::Up } else { Key::Down };
            return self.key_bytes(key).repeat(count);
        }
        self.term.scroll_display(Scroll::Delta(lines));
        Vec::new()
    }

    /// The web address at a cell of the screen as drawn, scrolled back or not
    /// (refine-phone-typing-and-links D4).
    pub fn link_at(&mut self, row: u16, col: u16) -> Option<String> {
        let point = hq_links::view_point(&self.term, usize::from(row), usize::from(col));
        self.links
            .at(&self.term, point)
            .map(|link| link.address().to_owned())
    }

    /// The arrow presses that bring the agent's cursor to a tapped cell on the cursor's own row:
    /// negative for ←, positive for →, counted in characters (a wide character is one press).
    /// A tap past the row's text stops at its end. None when the tap is on another row, the
    /// cursor is hidden, or the view is scrolled back (add-phone-cursor-movement D2).
    pub fn cursor_steps(&self, row: u16, col: u16) -> Option<i32> {
        if self.term.grid().display_offset() != 0
            || !self.term.mode().contains(TermMode::SHOW_CURSOR)
        {
            return None;
        }
        let cursor = self.term.grid().cursor.point;
        if i32::from(row) != cursor.line.0 {
            return None;
        }
        let line = &self.term.grid()[cursor.line];
        let columns = self.term.columns();
        let text_end = (0..columns)
            .rev()
            .find(|&column| !matches!(line[Column(column)].c, ' ' | '\0'))
            .map_or(0, |last| last + 1);
        let from = cursor.column.0;
        let mut to = usize::from(col).min(columns);
        if to > from {
            to = to.min(text_end.max(from));
        }
        let (low, high) = if to < from { (to, from) } else { (from, to) };
        let presses = (low..high)
            .filter(|&column| {
                !line[Column(column)]
                    .flags
                    .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
            })
            .count() as i32;
        Some(if to < from { -presses } else { presses })
    }

    /// Whether the program asked for pastes to be bracketed.
    pub fn bracketed_paste(&self) -> bool {
        self.term.mode().contains(TermMode::BRACKETED_PASTE)
    }

    pub fn scroll_to_bottom(&mut self) -> bool {
        let moved = self.term.grid().display_offset() != 0;
        self.term.scroll_display(Scroll::Bottom);
        moved
    }

    /// The bytes a key sends, as the agent's current modes expect them.
    pub fn key_bytes(&self, key: Key) -> &'static [u8] {
        let app_cursor = self.term.mode().contains(TermMode::APP_CURSOR);
        match key {
            Key::One => b"1",
            Key::Two => b"2",
            Key::Three => b"3",
            Key::Escape => b"\x1b",
            Key::ShiftTab => b"\x1b[Z",
            Key::Up if app_cursor => b"\x1bOA",
            Key::Up => b"\x1b[A",
            Key::Down if app_cursor => b"\x1bOB",
            Key::Down => b"\x1b[B",
            Key::Left if app_cursor => b"\x1bOD",
            Key::Left => b"\x1b[D",
            Key::Right if app_cursor => b"\x1bOC",
            Key::Right => b"\x1b[C",
            Key::Tab => b"\t",
            Key::CtrlC => b"\x03",
            Key::CtrlD => b"\x04",
            Key::Enter => b"\r",
        }
    }

    pub fn screen(&self) -> Screen {
        let cols = self.term.columns();
        let rows = self.term.screen_lines();
        let mut lines: Vec<Vec<Span>> = (0..rows).map(|_| Vec::new()).collect();
        let mut mergeable: Vec<bool> = vec![false; rows];
        let content = self.term.renderable_content();
        let offset = content.display_offset as i32;
        for indexed in content.display_iter {
            let Ok(row) = usize::try_from(indexed.point.line.0 + offset) else {
                continue;
            };
            if row >= rows {
                continue;
            }
            let cell = indexed.cell;
            if cell
                .flags
                .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
            {
                continue;
            }
            let (mut fg, mut bg) = (paint(cell.fg), paint(cell.bg));
            if cell.flags.contains(Flags::INVERSE) {
                std::mem::swap(&mut fg, &mut bg);
            }
            let style = (
                cell.flags.contains(Flags::BOLD),
                cell.flags.contains(Flags::ITALIC),
                cell.flags.intersects(Flags::ALL_UNDERLINES),
                cell.flags.contains(Flags::STRIKEOUT),
                cell.flags.contains(Flags::DIM),
            );
            // Hidden text keeps its place and shows nothing, as in the desktop's pane.
            let hidden = cell.flags.contains(Flags::HIDDEN);
            let shown = if hidden { ' ' } else { cell.c };
            let wide = cell.flags.contains(Flags::WIDE_CHAR);
            let extra = cell.zerowidth().filter(|_| !hidden);
            let simple = !wide && extra.is_none_or(<[char]>::is_empty);
            let col = indexed.point.column.0 as u16;
            let line = &mut lines[row];
            match line.last_mut() {
                Some(last)
                    if simple
                        && mergeable[row]
                        && last.fg == fg
                        && last.bg == bg
                        && (
                            last.bold,
                            last.italic,
                            last.underline,
                            last.strike,
                            last.dim,
                        ) == style
                        && last.col + last.cells == col =>
                {
                    last.text.push(shown);
                    last.cells += 1;
                }
                _ => {
                    let mut text = String::with_capacity(4);
                    text.push(shown);
                    if let Some(extra) = extra {
                        for ch in extra {
                            text.push(*ch);
                        }
                    }
                    line.push(Span {
                        col,
                        cells: if wide { 2 } else { 1 },
                        text,
                        fg,
                        bg,
                        bold: style.0,
                        italic: style.1,
                        underline: style.2,
                        strike: style.3,
                        dim: style.4,
                    });
                    mergeable[row] = simple;
                }
            }
        }
        let cursor = content.cursor.point;
        Screen {
            cols: cols as u16,
            rows: rows as u16,
            lines,
            cursor_row: u16::try_from(cursor.line.0 + offset).unwrap_or(0),
            cursor_col: cursor.column.0 as u16,
            cursor_visible: offset == 0 && self.term.mode().contains(TermMode::SHOW_CURSOR),
            scrolled_back: content.display_offset as u32,
            history: self.term.history_size() as u32,
        }
    }

    #[cfg(test)]
    pub fn text(&self) -> String {
        self.screen()
            .lines
            .iter()
            .map(|line| {
                let mut text = String::new();
                for span in line {
                    while text.chars().count() < usize::from(span.col) {
                        text.push(' ');
                    }
                    text.push_str(&span.text);
                }
                text.trim_end().to_owned()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
}

fn paint(color: Color) -> Paint {
    match color {
        Color::Spec(rgb) => Paint::Rgb {
            rgb: (u32::from(rgb.r) << 16) | (u32::from(rgb.g) << 8) | u32::from(rgb.b),
        },
        Color::Indexed(index) => indexed(index),
        Color::Named(NamedColor::Background) => Paint::Background,
        Color::Named(named) => match named as usize {
            index @ 0..16 => Paint::Ansi { index: index as u8 },
            _ => Paint::Foreground,
        },
    }
}

/// The 256-colour table above the theme's 16: a 6×6×6 cube, then 24 greys.
fn indexed(index: u8) -> Paint {
    match index {
        0..16 => Paint::Ansi { index },
        16..232 => {
            let i = u32::from(index - 16);
            let level = |v: u32| if v == 0 { 0 } else { 55 + v * 40 };
            Paint::Rgb {
                rgb: (level(i / 36) << 16) | (level((i / 6) % 6) << 8) | level(i % 6),
            }
        }
        _ => {
            let grey = 8 + u32::from(index - 232) * 10;
            Paint::Rgb {
                rgb: (grey << 16) | (grey << 8) | grey,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A terminal whose agent asked for SGR wheel reports, as Claude Code's fullscreen mode does.
    fn full_screen() -> Terminal {
        let mut terminal = Terminal::new(40, 10);
        terminal.feed(b"\x1b[?1049h\x1b[?1000h\x1b[?1006h");
        terminal
    }

    fn reports(bytes: &[u8]) -> usize {
        String::from_utf8_lossy(bytes).matches("\x1b[<").count()
    }

    #[test]
    fn up_to_three_scroll_batches_are_in_flight_while_output_stays_under_budget() {
        let mut terminal = full_screen();
        let start = Instant::now();
        let Dragged::Send(first) = terminal.drag(2, 5, 5, start) else {
            panic!("first batch goes at once");
        };
        assert_eq!(reports(&first.bytes), 2);
        assert_eq!(first.depth, 1);

        // Small output (like Claude Code's ~274 B/batch) allows up to three in flight.
        terminal.feed(&vec![b'a'; 300]);
        let Dragged::Send(second) = terminal.drag(3, 5, 5, start + Duration::from_millis(10))
        else {
            panic!("second batch goes while under budget");
        };
        assert_eq!(reports(&second.bytes), 3);
        assert_eq!(second.depth, 2);

        terminal.feed(&vec![b'b'; 300]);
        let Dragged::Send(third) = terminal.drag(4, 5, 5, start + Duration::from_millis(20)) else {
            panic!("third batch goes while under budget");
        };
        assert_eq!(reports(&third.bytes), 4);
        assert_eq!(third.depth, 3);

        // Fourth waits while three are in flight, coalescing kept drags.
        assert_eq!(
            terminal.drag(2, 5, 5, start + Duration::from_millis(25)),
            Dragged::Waiting
        );
        assert_eq!(
            terminal.drag(3, 5, 5, start + Duration::from_millis(30)),
            Dragged::Waiting
        );

        // Oldest batch answered -> queued drags go as one batch.
        let (rtt, next) = terminal.batch_answered(first.id, start + Duration::from_millis(80));
        assert_eq!(rtt, Some(Duration::from_millis(80)));
        let fourth = next.expect("waiting lines leave when a slot opens");
        assert_eq!(reports(&fourth.bytes), 5);
        assert_eq!(fourth.depth, 3);

        // Draining the rest leaves nothing waiting.
        assert_eq!(
            terminal
                .batch_answered(second.id, start + Duration::from_millis(90))
                .1,
            None
        );
        assert_eq!(
            terminal
                .batch_answered(third.id, start + Duration::from_millis(100))
                .1,
            None
        );
        assert_eq!(
            terminal
                .batch_answered(fourth.id, start + Duration::from_millis(110))
                .1,
            None
        );
    }

    #[test]
    fn heavy_output_falls_back_to_one_batch_at_a_time() {
        let mut terminal = full_screen();
        let start = Instant::now();
        let Dragged::Send(first) = terminal.drag(2, 5, 5, start) else {
            panic!("first batch");
        };
        // 16 KB of output since the oldest unanswered batch holds back the next batch.
        terminal.feed(&vec![b'x'; SCROLL_OUTPUT_BUDGET]);
        assert_eq!(terminal.drag(3, 5, 5, start), Dragged::Waiting);
        assert_eq!(terminal.drag(4, 5, 5, start), Dragged::Waiting);

        let (_, next) = terminal.batch_answered(first.id, start + Duration::from_millis(50));
        let second = next.expect("waited lines go once oldest batch is answered");
        assert_eq!(reports(&second.bytes), 7);
        assert_eq!(second.depth, 1);
    }

    #[test]
    fn a_batch_is_at_most_ten_reports_and_one_is_kept() {
        let mut terminal = full_screen();
        let start = Instant::now();
        let Dragged::Send(first) = terminal.drag(1, 5, 5, start) else {
            panic!("sent");
        };
        assert_eq!(reports(&first.bytes), 1);
        let Dragged::Send(second) = terminal.drag(1, 5, 5, start) else {
            panic!("second");
        };
        let Dragged::Send(third) = terminal.drag(1, 5, 5, start) else {
            panic!("third");
        };
        for _ in 0..50 {
            assert_eq!(terminal.drag(1, 5, 5, start), Dragged::Waiting);
        }
        let (_, fourth) = terminal.batch_answered(first.id, start);
        let fourth = fourth.unwrap();
        assert_eq!(reports(&fourth.bytes), 10, "one batch is ten reports, kept");
        assert_eq!(
            terminal.batch_answered(second.id, start).1,
            None,
            "the rest of a fast drag is dropped"
        );
        assert_eq!(terminal.batch_answered(third.id, start).1, None);
        assert_eq!(terminal.batch_answered(fourth.id, start).1, None);
    }

    #[test]
    fn an_unanswered_batch_stops_holding_after_two_seconds_and_ignores_stale_answer() {
        let mut terminal = full_screen();
        let start = Instant::now();
        let Dragged::Send(first) = terminal.drag(1, 5, 5, start) else {
            panic!("first");
        };
        terminal.feed(&vec![b'x'; SCROLL_OUTPUT_BUDGET]);
        assert_eq!(
            terminal.drag(1, 5, 5, start + Duration::from_secs(1)),
            Dragged::Waiting
        );
        let Dragged::Send(second) = terminal.drag(1, 5, 5, start + Duration::from_secs(3)) else {
            panic!("stale batch cleared after 2 s");
        };
        assert_eq!(second.depth, 1);
        // A late answer for the expired first batch does not clear the newer second batch.
        terminal.feed(&vec![b'y'; SCROLL_OUTPUT_BUDGET]);
        assert_eq!(
            terminal.batch_answered(first.id, start + Duration::from_millis(3100)),
            (None, None)
        );
        assert_eq!(
            terminal.drag(1, 5, 5, start + Duration::from_millis(3200)),
            Dragged::Waiting
        );
    }

    #[test]
    fn opposite_drags_cancel_out_and_history_scrolls_at_once() {
        let mut terminal = full_screen();
        let start = Instant::now();
        let Dragged::Send(first) = terminal.drag(3, 5, 5, start) else {
            panic!("first");
        };
        terminal.feed(&vec![b'x'; SCROLL_OUTPUT_BUDGET]);
        terminal.drag(2, 5, 5, start);
        terminal.drag(-2, 5, 5, start);
        assert_eq!(
            terminal.batch_answered(first.id, start).1,
            None,
            "they cancelled"
        );
        let mut inline = Terminal::new(40, 10);
        assert_eq!(inline.drag(3, 5, 5, start), Dragged::Local);
    }

    #[test]
    fn output_lands_on_the_screen_with_its_colours() {
        let mut terminal = Terminal::new(20, 4);
        terminal
            .feed(b"plain \x1b[31mred\x1b[0m \x1b[38;2;1;2;3mexact\x1b[0m\r\n\x1b[1;7mbold\x1b[0m");
        assert_eq!(terminal.text(), "plain red exact\nbold\n\n");
        let screen = terminal.screen();
        let red = screen.lines[0]
            .iter()
            .find(|span| span.text == "red")
            .unwrap();
        assert_eq!(red.fg, Paint::Ansi { index: 1 });
        let exact = screen.lines[0]
            .iter()
            .find(|span| span.text == "exact")
            .unwrap();
        assert_eq!(exact.fg, Paint::Rgb { rgb: 0x010203 });
        let bold = &screen.lines[1][0];
        assert!(bold.bold);
        // Inverse swaps the defaults, so the app paints them from its theme.
        assert_eq!((bold.fg, bold.bg), (Paint::Background, Paint::Foreground));
        assert_eq!((screen.cursor_row, screen.cursor_col), (1, 4));
    }

    #[test]
    fn history_scrolls_back_and_hides_the_cursor() {
        let mut terminal = Terminal::new(10, 3);
        for line in 0..10 {
            terminal.feed(format!("line {line}\r\n").as_bytes());
        }
        assert_eq!(terminal.screen().history, 8);
        assert!(
            terminal.scroll(2, 0, 0).is_empty(),
            "nothing goes to the agent"
        );
        let screen = terminal.screen();
        assert_eq!(screen.scrolled_back, 2);
        assert!(!screen.cursor_visible);
        assert!(terminal.text().starts_with("line 6"), "{}", terminal.text());
        terminal.scroll_to_bottom();
        assert_eq!(terminal.screen().scrolled_back, 0);
    }

    /// Claude Code 2.1.312 draws on the alternate screen with SGR mouse reports.
    #[test]
    fn a_full_screen_agent_with_the_mouse_gets_wheel_reports_at_the_cell() {
        let mut terminal = Terminal::new(40, 10);
        terminal.feed(b"\x1b[?1049h\x1b[?1000h\x1b[?1002h\x1b[?1003h\x1b[?1006h");
        assert_eq!(terminal.scroll(2, 4, 7), b"\x1b[<64;8;5M\x1b[<64;8;5M");
        assert_eq!(terminal.scroll(-1, 4, 7), b"\x1b[<65;8;5M");
        assert_eq!(
            terminal.scroll(30, 99, 99),
            b"\x1b[<64;40;10M".repeat(10),
            "clamped to the grid, ten at most"
        );
        assert_eq!(terminal.screen().scrolled_back, 0);
    }

    #[test]
    fn a_full_screen_agent_without_the_mouse_gets_arrows() {
        let mut terminal = Terminal::new(40, 10);
        terminal.feed(b"\x1b[?1049h");
        assert_eq!(terminal.scroll(2, 0, 0), b"\x1b[A\x1b[A");
        terminal.feed(b"\x1b[?1h");
        assert_eq!(terminal.scroll(-1, 0, 0), b"\x1bOB");
        // Mouse reports in the old encoding are not used, as on the desktop.
        terminal.feed(b"\x1b[?1000h");
        assert_eq!(terminal.scroll(1, 0, 0), b"\x1bOA");
    }

    #[test]
    fn a_tap_on_the_cursors_row_counts_the_arrows_to_it() {
        let mut terminal = Terminal::new(30, 4);
        // A prompt, then "abcdef" with the cursor after it, as Claude Code draws it.
        terminal.feed(b"> abcdef");
        assert_eq!(terminal.cursor_steps(0, 4), Some(-4), "to the c");
        assert_eq!(terminal.cursor_steps(0, 8), Some(0), "already there");
        assert_eq!(
            terminal.cursor_steps(0, 25),
            Some(0),
            "past the text stops at its end"
        );
        assert_eq!(terminal.cursor_steps(1, 4), None, "another row");
        terminal.feed(b"\x1b[4D");
        assert_eq!(
            terminal.cursor_steps(0, 7),
            Some(3),
            "right, to before the f"
        );
        assert_eq!(terminal.cursor_steps(0, 25), Some(4), "to the end");
        terminal.feed(b"\x1b[?25l");
        assert_eq!(terminal.cursor_steps(0, 2), None, "the cursor is hidden");
    }

    #[test]
    fn a_wide_character_is_one_press() {
        let mut terminal = Terminal::new(30, 4);
        terminal.feed("> 日本x".as_bytes());
        // Cells: "> " 0-1, 日 2-3, 本 4-5, x 6, the cursor at 7.
        assert_eq!(terminal.cursor_steps(0, 2), Some(-3));
        assert_eq!(
            terminal.cursor_steps(0, 3),
            Some(-2),
            "the second half of 日 rounds right"
        );
    }

    #[test]
    fn left_and_right_follow_the_cursor_mode() {
        let mut terminal = Terminal::new(10, 3);
        assert_eq!(terminal.key_bytes(Key::Left), b"\x1b[D");
        assert_eq!(terminal.key_bytes(Key::Right), b"\x1b[C");
        terminal.feed(b"\x1b[?1h");
        assert_eq!(terminal.key_bytes(Key::Left), b"\x1bOD");
        assert_eq!(terminal.key_bytes(Key::Right), b"\x1bOC");
    }

    #[test]
    fn a_tapped_cell_gives_its_web_link() {
        let mut terminal = Terminal::new(20, 4);
        terminal.feed(b"go https://example.com/long/path ok\r\n");
        terminal.feed(b"\x1b]8;;file:///etc/hosts\x07hosts\x1b]8;;\x07");
        let whole = Some("https://example.com/long/path".to_owned());
        assert_eq!(terminal.link_at(0, 10), whole);
        assert_eq!(
            terminal.link_at(1, 3),
            whole,
            "the row the terminal wrapped"
        );
        assert_eq!(terminal.link_at(0, 1), None, "beside the link");
        assert_eq!(terminal.link_at(2, 1), None, "not a web link");
    }

    #[test]
    fn a_link_is_found_where_it_is_drawn_while_scrolled_back() {
        let mut terminal = Terminal::new(30, 3);
        terminal.feed(b"\x1b]8;;https://example.com/docs\x07docs\x1b]8;;\x07\r\n");
        for line in 0..4 {
            terminal.feed(format!("line {line}\r\n").as_bytes());
        }
        assert_eq!(terminal.link_at(0, 1), None);
        terminal.scroll(3, 0, 0);
        assert_eq!(terminal.screen().scrolled_back, 3);
        assert_eq!(
            terminal.link_at(0, 1).as_deref(),
            Some("https://example.com/docs")
        );
    }

    #[test]
    fn arrows_follow_the_cursor_mode_and_replies_are_returned() {
        let mut terminal = Terminal::new(10, 3);
        assert_eq!(terminal.key_bytes(Key::Up), b"\x1b[A");
        terminal.feed(b"\x1b[?1h");
        assert_eq!(terminal.key_bytes(Key::Up), b"\x1bOA");
        assert_eq!(terminal.key_bytes(Key::ShiftTab), b"\x1b[Z");
        // A cursor position query is answered.
        assert_eq!(terminal.feed(b"\x1b[6n"), b"\x1b[1;1R");
    }

    #[test]
    fn resizing_changes_the_grid() {
        let mut terminal = Terminal::new(10, 3);
        terminal.resize(54, 40);
        assert_eq!(terminal.size(), (54, 40));
        assert_eq!(terminal.screen().lines.len(), 40);
    }

    #[test]
    fn wide_and_combining_cells_stay_separate_spans() {
        let mut terminal = Terminal::new(10, 2);
        terminal.feed("日abc\r\ne\u{0301}x".as_bytes());
        let screen = terminal.screen();
        let row0 = &screen.lines[0];
        assert_eq!(row0[0].col, 0);
        assert_eq!(row0[0].cells, 2);
        assert_eq!(row0[0].text, "日");
        assert_eq!(row0[1].col, 2);
        assert!(row0[1].text.starts_with("abc"));

        let row1 = &screen.lines[1];
        assert_eq!(row1[0].col, 0);
        assert_eq!(row1[0].cells, 1);
        assert_eq!(row1[0].text, "e\u{0301}");
        assert_eq!(row1[1].col, 1);
        assert!(row1[1].text.starts_with('x'));
    }

    #[test]
    fn scroll_batch_add_saturates_extreme_values() {
        let mut batch = ScrollBatch::default();
        batch.add(i32::MAX, 0, 0);
        batch.add(i32::MAX, 0, 0);
        assert_eq!(batch.pending, SCROLL_KEPT);
        batch.add(i32::MIN, 0, 0);
        assert_eq!(batch.pending, -SCROLL_KEPT);
    }

    #[test]
    fn an_update_left_unfinished_is_shown_when_due() {
        let mut terminal = Terminal::new(20, 3);
        terminal.feed(b"\x1b[?2026hstuck");
        let ends = terminal.update_ends().expect("inside an update");
        assert_eq!(
            terminal.end_stale_update(ends - Duration::from_millis(1)),
            None
        );
        assert_eq!(terminal.text(), "\n\n");
        assert_eq!(terminal.end_stale_update(ends), Some(Vec::new()));
        assert_eq!(terminal.text(), "stuck\n\n");
        assert_eq!(terminal.update_ends(), None);
    }

    #[test]
    fn struck_and_hidden_text_reach_the_screen_as_sent() {
        let mut terminal = Terminal::new(20, 2);
        terminal.feed(b"\x1b[9mold\x1b[0m \x1b[8msecret\x1b[0m end");
        let line = &terminal.screen().lines[0];
        assert_eq!((line[0].text.as_str(), line[0].strike), ("old", true));
        assert!(line[1..].iter().all(|span| !span.strike));
        let shown: String = line.iter().map(|span| span.text.as_str()).collect();
        assert_eq!(
            shown.trim_end(),
            "old        end",
            "hidden text keeps its place"
        );
    }
}
