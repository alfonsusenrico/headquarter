//! Host-side in-memory terminal state and VT snapshot serializer for late attachers
//! (`fix-inline-catchup-replay` D1, D2). Keeps at most [`HISTORY`] lines of
//! scrollback in RAM only (never written to disk or logs) so reattaching desktop, phone,
//! and CLI clients receive a compact, sequence-safe snapshot instead of a raw 1 MiB slice.

use std::fmt::Write as _;
use std::time::Instant;

use alacritty_terminal::event::VoidListener;
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::cell::{Cell, Flags};
use alacritty_terminal::term::{Config, Term};
use alacritty_terminal::vte::ansi::{Color, NamedColor, Processor, StdSyncHandler};

use hq_signals::updates::UpdateLimit;

use crate::modes::Modes;

/// Scrollback lines kept in memory per live session: as many as the desktop's pane keeps,
/// since the host's copy is all an attaching client gets (fix-agy-reprint-on-open D4).
/// About 29 MB at 120 columns when full, taken only as lines are printed.
pub const HISTORY: usize = 10_000;
/// The latest lines a phone is sent.
pub const PHONE_HISTORY: usize = 1500;
const INITIAL_COLS: u16 = 80;
const INITIAL_ROWS: u16 = 24;

#[derive(Clone, Copy)]
struct TermSize {
    cols: u16,
    rows: u16,
}

impl Dimensions for TermSize {
    fn total_lines(&self) -> usize {
        usize::from(self.rows)
    }

    fn screen_lines(&self) -> usize {
        usize::from(self.rows)
    }

    fn columns(&self) -> usize {
        usize::from(self.cols)
    }
}

pub struct TerminalBuffer {
    term: Term<VoidListener>,
    processor: Processor<StdSyncHandler>,
    size: TermSize,
    update: UpdateLimit,
}

impl TerminalBuffer {
    pub fn new() -> Self {
        let size = TermSize {
            cols: INITIAL_COLS,
            rows: INITIAL_ROWS,
        };
        let config = Config {
            scrolling_history: HISTORY,
            ..Config::default()
        };
        TerminalBuffer {
            term: Term::new(config, &size, VoidListener),
            processor: Processor::new(),
            size,
            update: UpdateLimit::default(),
        }
    }

    pub fn feed(&mut self, bytes: &[u8]) {
        let now = Instant::now();
        self.end_stale_update(now);
        self.processor.advance(&mut self.term, bytes);
        let inside = self.processor.sync_timeout().sync_timeout().is_some();
        self.update.fed(inside, now);
    }

    /// Takes in what an agent printed in an update it has not ended in time, as viewers do
    /// by then (fix-phone-link-and-screen D3).
    pub fn end_stale_update(&mut self, now: Instant) {
        if self.update.over(now) {
            self.processor.stop_sync(&mut self.term);
        }
    }

    /// Whether lines have scrolled off the screen.
    pub fn scrolled(&self) -> bool {
        self.term.grid().history_size() > 0
    }

    pub fn size(&self) -> (u16, u16) {
        (self.size.cols, self.size.rows)
    }

    /// The screen and history for viewers that already show an earlier state: it replaces
    /// what they have in one go, so nothing scrolls past (fix-agy-reprint-on-open D3).
    pub fn replacement(&self, modes: &Modes, history: usize) -> Vec<u8> {
        // Back to plain text, no margins and autowrap, which the snapshot counts on.
        let mut bytes = b"\x1b[?2026h\x1b[0m\x1b[?6l\x1b[r\x1b[?7h\x1b[H\x1b[2J\x1b[3J".to_vec();
        bytes.extend(self.snapshot(modes, history));
        bytes.extend(modes.restate());
        bytes.extend(b"\x1b[?2026l");
        bytes
    }

    pub fn resize(&mut self, cols: u16, rows: u16) {
        let next = TermSize {
            cols: cols.max(1),
            rows: rows.max(1),
        };
        if self.size.cols == next.cols && self.size.rows == next.rows {
            return;
        }
        self.size = next;
        self.term.resize(next);
    }

    /// Produces a self-contained VT byte stream reproducing the current primary screen
    /// and up to `history` lines of scrollback, or only `modes.preamble()` when the agent is
    /// on the alternate screen.
    pub fn snapshot(&self, modes: &Modes, history: usize) -> Vec<u8> {
        let preamble = modes.preamble();
        if modes.alternate_screen() {
            return preamble;
        }

        let grid = self.term.grid();
        let history = i32::try_from(grid.history_size().min(history)).unwrap_or(0);
        let screen_lines = i32::try_from(grid.screen_lines()).unwrap_or(0);
        let cols = grid.columns();
        let cursor = grid.cursor.point;
        let cursor_line = cursor.line.0.clamp(0, screen_lines.saturating_sub(1));
        let cursor_col = cursor.column.0.min(cols.saturating_sub(1));

        // Find the oldest non-empty line and newest meaningful viewport row.
        let mut first_line: Option<i32> = None;
        let mut last_content_line: Option<i32> = None;
        for row_idx in -history..screen_lines {
            let row = &grid[Line(row_idx)];
            if row_content_len(row, cols) > 0 {
                first_line.get_or_insert(row_idx);
                last_content_line = Some(row_idx);
            }
        }

        let Some(first) = first_line else {
            // Blank screen: emit only active modes (and cursor position if moved).
            let mut out = String::new();
            if cursor_line > 0 || cursor_col > 0 {
                let _ = write!(out, "\x1b[{};{}H", cursor_line + 1, cursor_col + 1);
            }
            let mut bytes = out.into_bytes();
            bytes.extend_from_slice(&preamble);
            return bytes;
        };

        let start = first.min(0);
        // When scrollback exists (`start < 0`), emit through the bottom of the viewport so
        // lines `-start..0` scroll into scrollback and `Line(0)` aligns with viewport row 0.
        let last_row = if start < 0 {
            screen_lines.saturating_sub(1)
        } else {
            last_content_line.unwrap_or(0).max(cursor_line)
        };
        let mut out = String::with_capacity(4096);
        let mut active = Style::default();
        let mut active_link: Option<String> = None;

        for row_idx in start..=last_row {
            let row = &grid[Line(row_idx)];
            let wrapped = cols > 0 && row[Column(cols - 1)].flags.contains(Flags::WRAPLINE);
            let len = if wrapped {
                cols
            } else {
                row_content_len(row, cols)
            };

            for col in 0..len {
                let cell = &row[Column(col)];
                if cell
                    .flags
                    .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
                {
                    continue;
                }
                let link = safe_hyperlink_uri(cell);
                if link != active_link {
                    if active_link.is_some() {
                        out.push_str("\x1b]8;;\x07");
                    }
                    if let Some(ref uri) = link {
                        let _ = write!(out, "\x1b]8;;{uri}\x07");
                    }
                    active_link = link;
                }
                let style = Style::from_cell(cell);
                if style != active {
                    write_sgr(&mut out, &style);
                    active = style;
                }
                out.push(cell.c);
                if let Some(extra) = cell.zerowidth() {
                    for &ch in extra {
                        out.push(ch);
                    }
                }
            }

            if row_idx < last_row {
                // Only rely on autowrap when the continuation row actually emits cells; if
                // it is blank, pending-wrap would otherwise stay on `row_idx` and lose a row.
                let next_has_content = wrapped && {
                    let next_row = &grid[Line(row_idx + 1)];
                    let next_wrapped =
                        cols > 0 && next_row[Column(cols - 1)].flags.contains(Flags::WRAPLINE);
                    next_wrapped || row_content_len(next_row, cols) > 0
                };
                if !next_has_content {
                    if active_link.take().is_some() {
                        out.push_str("\x1b]8;;\x07");
                    }
                    if active != Style::default() {
                        out.push_str("\x1b[0m");
                        active = Style::default();
                    }
                    out.push_str("\r\n");
                }
            }
        }

        // Close any active OSC 8 link and reset SGR before positioning cursor.
        if active_link.take().is_some() {
            out.push_str("\x1b]8;;\x07");
        }
        if active != Style::default() {
            out.push_str("\x1b[0m");
        }
        let move_up = last_row - cursor_line;
        if move_up > 0 {
            let _ = write!(out, "\x1b[{move_up}A");
        }
        out.push('\r');
        if cursor_col > 0 {
            let _ = write!(out, "\x1b[{cursor_col}C");
        }

        // Restore active cursor SGR template so subsequent agent output inherits it.
        let cursor_style = Style::from_cell(&grid.cursor.template);
        if cursor_style != Style::default() {
            write_sgr(&mut out, &cursor_style);
        }

        let mut bytes = out.into_bytes();
        bytes.extend_from_slice(&preamble);
        bytes
    }
}

fn safe_hyperlink_uri(cell: &Cell) -> Option<String> {
    let link = cell.hyperlink()?;
    let uri = link.uri();
    let valid = !uri.is_empty() && !uri.chars().any(char::is_control);
    valid.then(|| uri.to_owned())
}

fn row_content_len(row: &alacritty_terminal::grid::Row<Cell>, cols: usize) -> usize {
    for col in (0..cols).rev() {
        let cell = &row[Column(col)];
        let has_extra = cell.zerowidth().is_some_and(|extra| !extra.is_empty());
        let styled_blank = cell.bg != Color::Named(NamedColor::Background)
            || cell.hyperlink().is_some()
            || cell.flags.intersects(
                Flags::INVERSE | Flags::UNDERLINE | Flags::DOUBLE_UNDERLINE | Flags::STRIKEOUT,
            );
        if cell.c != ' ' || has_extra || styled_blank {
            return col + 1;
        }
    }
    0
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Style {
    fg: Color,
    bg: Color,
    bold: bool,
    dim: bool,
    italic: bool,
    underline: bool,
    double_underline: bool,
    inverse: bool,
    hidden: bool,
    strikeout: bool,
}

impl Default for Style {
    fn default() -> Self {
        Style {
            fg: Color::Named(NamedColor::Foreground),
            bg: Color::Named(NamedColor::Background),
            bold: false,
            dim: false,
            italic: false,
            underline: false,
            double_underline: false,
            inverse: false,
            hidden: false,
            strikeout: false,
        }
    }
}

impl Style {
    fn from_cell(cell: &Cell) -> Self {
        let flags = cell.flags;
        Style {
            fg: cell.fg,
            bg: cell.bg,
            bold: flags.contains(Flags::BOLD),
            dim: flags.contains(Flags::DIM),
            italic: flags.contains(Flags::ITALIC),
            underline: flags.contains(Flags::UNDERLINE),
            double_underline: flags.contains(Flags::DOUBLE_UNDERLINE),
            inverse: flags.contains(Flags::INVERSE),
            hidden: flags.contains(Flags::HIDDEN),
            strikeout: flags.contains(Flags::STRIKEOUT),
        }
    }
}

fn write_sgr(out: &mut String, style: &Style) {
    out.push_str("\x1b[0");
    if style.bold {
        out.push_str(";1");
    }
    if style.dim {
        out.push_str(";2");
    }
    if style.italic {
        out.push_str(";3");
    }
    if style.double_underline {
        out.push_str(";21");
    } else if style.underline {
        out.push_str(";4");
    }
    if style.inverse {
        out.push_str(";7");
    }
    if style.hidden {
        out.push_str(";8");
    }
    if style.strikeout {
        out.push_str(";9");
    }
    write_color(out, style.fg, true);
    write_color(out, style.bg, false);
    out.push('m');
}

fn write_color(out: &mut String, color: Color, fg: bool) {
    match color {
        Color::Named(NamedColor::Foreground) if fg => {}
        Color::Named(NamedColor::Background) if !fg => {}
        Color::Named(named) => {
            if let Some(code) = named_sgr_code(named, fg) {
                let _ = write!(out, ";{code}");
            }
        }
        Color::Indexed(index) => {
            let prefix = if fg { "38;5" } else { "48;5" };
            let _ = write!(out, ";{prefix};{index}");
        }
        Color::Spec(rgb) => {
            let prefix = if fg { "38;2" } else { "48;2" };
            let _ = write!(out, ";{prefix};{};{};{}", rgb.r, rgb.g, rgb.b);
        }
    }
}

fn named_sgr_code(named: NamedColor, fg: bool) -> Option<u8> {
    let base: u8 = match named {
        NamedColor::Black => 0,
        NamedColor::Red => 1,
        NamedColor::Green => 2,
        NamedColor::Yellow => 3,
        NamedColor::Blue => 4,
        NamedColor::Magenta => 5,
        NamedColor::Cyan => 6,
        NamedColor::White => 7,
        NamedColor::BrightBlack => return Some(if fg { 90 } else { 100 }),
        NamedColor::BrightRed => return Some(if fg { 91 } else { 101 }),
        NamedColor::BrightGreen => return Some(if fg { 92 } else { 102 }),
        NamedColor::BrightYellow => return Some(if fg { 93 } else { 103 }),
        NamedColor::BrightBlue => return Some(if fg { 94 } else { 104 }),
        NamedColor::BrightMagenta => return Some(if fg { 95 } else { 105 }),
        NamedColor::BrightCyan => return Some(if fg { 96 } else { 106 }),
        NamedColor::BrightWhite => return Some(if fg { 97 } else { 107 }),
        _ => return None,
    };
    Some(if fg { 30 + base } else { 40 + base })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rendered_lines(bytes: &[u8], cols: u16, rows: u16) -> Vec<String> {
        let mut buf = TerminalBuffer::new();
        buf.resize(cols, rows);
        buf.feed(bytes);
        let grid = buf.term.grid();
        let history = i32::try_from(grid.history_size()).unwrap_or(0);
        let screen_lines = i32::try_from(grid.screen_lines()).unwrap_or(0);
        (-history..screen_lines)
            .map(|row| {
                let line = &grid[Line(row)];
                (0..grid.columns())
                    .filter_map(|c| {
                        let cell = &line[Column(c)];
                        (!cell
                            .flags
                            .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER))
                        .then_some(cell.c)
                    })
                    .collect::<String>()
                    .trim_end()
                    .to_owned()
            })
            .filter(|line| !line.is_empty())
            .collect()
    }

    #[test]
    fn inline_spinner_burst_shrinks_to_compact_snapshot() {
        let mut buf = TerminalBuffer::new();
        let mut modes = Modes::new();
        let mut feed = |chunk: &[u8]| {
            modes.observe(chunk);
            buf.feed(chunk);
        };

        feed(b"\x1b[?2004hCompleted header\r\n");
        // Emit >1.2 MiB of RGB spinner frames + DSR queries that would overflow a 1 MiB byte ring.
        let frame = b"\r\x1b[2K\x1b[38;2;138;180;255m\xe2\xa0\x8b Thinking... \x1b[6n\x1b[0m";
        for _ in 0..25_000 {
            feed(frame);
        }
        feed(b"\r\x1b[2K\x1b[38;2;74;222;128mDone.\x1b[0m\r\n> ");

        let snap = buf.snapshot(&modes, HISTORY);
        assert!(
            snap.len() < 4096,
            "snapshot should drop superseded spinner frames, got {} bytes",
            snap.len()
        );
        let text = String::from_utf8_lossy(&snap);
        assert!(
            !text.contains("\x1b[6n"),
            "snapshot must not contain historical DSR queries"
        );
        assert!(
            text.contains("\x1b[?2004h"),
            "active modes preamble must be preserved"
        );

        let lines = rendered_lines(&snap, 80, 24);
        assert_eq!(lines, vec!["Completed header", "Done.", ">"]);
    }

    #[test]
    fn wrapped_lines_reflow_cleanly_at_different_viewer_widths() {
        let mut buf = TerminalBuffer::new();
        buf.resize(80, 24);
        let long = "a".repeat(95);
        buf.feed(format!("{long}\r\nnext\r\n").as_bytes());
        let snap = buf.snapshot(&Modes::new(), HISTORY);

        // Replay into a narrow 48-column phone terminal: wrapped row has no hard break.
        let phone = rendered_lines(&snap, 48, 24);
        assert_eq!(phone.len(), 3, "95 chars at 48 cols = 2 rows + 'next'");
        assert_eq!(phone[0].len(), 48);
        assert_eq!(phone[1].len(), 47);
        assert_eq!(phone[2], "next");
    }

    #[test]
    fn wide_cjk_and_truecolor_sgr_round_trip() {
        let mut buf = TerminalBuffer::new();
        buf.feed("\x1b[1;38;2;36;87;197m你好 world\x1b[0m\r\n".as_bytes());
        let snap = buf.snapshot(&Modes::new(), HISTORY);

        let mut dst = TerminalBuffer::new();
        dst.feed(&snap);
        let row = &dst.term.grid()[Line(0)];
        assert_eq!(row[Column(0)].c, '你');
        assert!(row[Column(0)].flags.contains(Flags::BOLD));
        assert_eq!(
            row[Column(0)].fg,
            Color::Spec(alacritty_terminal::vte::ansi::Rgb {
                r: 36,
                g: 87,
                b: 197
            })
        );
        assert_eq!(row[Column(2)].c, '好');
        assert_eq!(row[Column(5)].c, 'w');
    }

    #[test]
    fn cursor_above_bottom_line_is_restored_accurately() {
        let mut buf = TerminalBuffer::new();
        buf.feed(b"prompt > \r\nstatus footer\x1b[1A\r\x1b[9C");
        let snap = buf.snapshot(&Modes::new(), HISTORY);

        let mut dst = TerminalBuffer::new();
        dst.feed(&snap);
        assert_eq!(dst.term.grid().cursor.point.line, Line(0));
        assert_eq!(dst.term.grid().cursor.point.column, Column(9));
    }

    #[test]
    fn alternate_screen_returns_modes_preamble_only() {
        let mut buf = TerminalBuffer::new();
        let mut modes = Modes::new();
        let data = b"\x1b[?1049h\x1b[?2004hfullscreen body";
        modes.observe(data);
        buf.feed(data);

        let snap = buf.snapshot(&modes, HISTORY);
        let text = String::from_utf8_lossy(&snap);
        assert!(!text.contains("fullscreen body"));
        assert!(text.contains("\x1b[?1049h"));
        assert!(text.contains("\x1b[?2004h"));
    }

    #[test]
    fn leading_blank_viewport_rows_preserve_vertical_position() {
        let mut buf = TerminalBuffer::new();
        buf.resize(40, 10);
        // Move to row 4 (1-based), write content, then place cursor on row 1, col 5.
        buf.feed(b"\x1b[4;1Hhello\x1b[1;5H");
        let snap = buf.snapshot(&Modes::new(), HISTORY);

        let mut dst = TerminalBuffer::new();
        dst.resize(40, 10);
        dst.feed(&snap);
        let grid = dst.term.grid();
        assert_eq!(grid[Line(0)][Column(0)].c, ' ');
        assert_eq!(grid[Line(3)][Column(0)].c, 'h');
        assert_eq!(grid.cursor.point.line, Line(0));
        assert_eq!(grid.cursor.point.column, Column(4));
    }

    #[test]
    fn history_with_blank_lower_viewport_aligns_viewport_and_cursor() {
        let mut buf = TerminalBuffer::new();
        buf.resize(40, 6);
        // Push 4 lines into scrollback (10 lines total on a 6-row viewport), then clear lower
        // rows and park cursor on viewport row 1 (0-based), col 3.
        for i in 0..10 {
            buf.feed(format!("line-{i}\r\n").as_bytes());
        }
        buf.feed(b"\x1b[3;1H\x1b[J\x1b[2;4H");
        let snap = buf.snapshot(&Modes::new(), HISTORY);

        let mut dst = TerminalBuffer::new();
        dst.resize(40, 6);
        dst.feed(&snap);
        let grid = dst.term.grid();
        assert_eq!(grid.cursor.point.line, Line(1));
        assert_eq!(grid.cursor.point.column, Column(3));
        let top_text: String = (0..6).map(|c| grid[Line(0)][Column(c)].c).collect();
        assert_eq!(top_text, "line-5");
    }

    #[test]
    fn wrapped_row_before_blank_continuation_keeps_cursor_row() {
        let mut buf = TerminalBuffer::new();
        buf.resize(10, 6);
        // Fill row 0 completely, wrap one char onto row 1, then erase row 1 leaving WRAPLINE
        // set on row 0 while row 1 is blank and cursor sits on row 1, col 0.
        buf.feed(b"0123456789X\x1b[2K\r");
        let snap = buf.snapshot(&Modes::new(), HISTORY);

        let mut dst = TerminalBuffer::new();
        dst.resize(10, 6);
        dst.feed(&snap);
        let grid = dst.term.grid();
        assert_eq!(grid.cursor.point.line, Line(1));
        assert_eq!(grid.cursor.point.column, Column(0));
    }

    #[test]
    fn osc8_hyperlinks_round_trip_across_rows_and_close_cleanly() {
        let mut buf = TerminalBuffer::new();
        buf.resize(20, 6);
        buf.feed(
            concat!(
                "see \x1b]8;;file:///tmp/demo%20deck.pdf\x1b\\Product\x1b]8;;\x1b\\ ok\r\n",
                "\x1b]8;;https://example.com/long\x07wrapped-hyperlink-label\x1b]8;;\x07 end"
            )
            .as_bytes(),
        );
        let snap = buf.snapshot(&Modes::new(), HISTORY);

        let mut dst = TerminalBuffer::new();
        dst.resize(20, 6);
        dst.feed(&snap);
        let grid = dst.term.grid();

        assert_eq!(grid[Line(0)][Column(3)].hyperlink(), None);
        assert_eq!(
            grid[Line(0)][Column(4)]
                .hyperlink()
                .as_ref()
                .map(|link| link.uri()),
            Some("file:///tmp/demo%20deck.pdf")
        );
        assert_eq!(
            grid[Line(0)][Column(10)]
                .hyperlink()
                .as_ref()
                .map(|link| link.uri()),
            Some("file:///tmp/demo%20deck.pdf")
        );
        assert_eq!(grid[Line(0)][Column(11)].hyperlink(), None);

        // Wrapped link spans row 1 col 0..20 and row 2 col 0..3, then closes before " end".
        assert_eq!(
            grid[Line(1)][Column(0)]
                .hyperlink()
                .as_ref()
                .map(|link| link.uri()),
            Some("https://example.com/long")
        );
        assert_eq!(
            grid[Line(2)][Column(2)]
                .hyperlink()
                .as_ref()
                .map(|link| link.uri()),
            Some("https://example.com/long")
        );
        assert_eq!(grid[Line(2)][Column(3)].hyperlink(), None);
    }

    /// Every line of a terminal, oldest first, with where its cursor is.
    fn everything(buffer: &TerminalBuffer) -> (Vec<String>, (i32, usize)) {
        let grid = buffer.term.grid();
        let history = i32::try_from(grid.history_size()).unwrap();
        let lines = i32::try_from(grid.screen_lines()).unwrap();
        let text = (-history..lines)
            .map(|line| {
                (0..grid.columns())
                    .map(|column| grid[Line(line)][Column(column)].c)
                    .collect::<String>()
                    .trim_end()
                    .to_owned()
            })
            .collect();
        (text, (grid.cursor.point.line.0, grid.cursor.point.column.0))
    }

    #[test]
    fn a_replacement_leaves_a_viewer_with_the_hosts_screen_and_history() {
        let mut host = TerminalBuffer::new();
        let mut viewer = TerminalBuffer::new();
        let mut modes = Modes::new();
        // What the viewer shows from before: other lines, a style, margins and a hidden cursor.
        let before = b"\x1b[?25l\x1b[?2004hold\r\nold\r\nold\x1b[7m\x1b[2;5r\x1b[?7l";
        viewer.feed(before);
        modes.observe(before);
        let mut chat = b"\x1b[?25h\x1b[?7h".to_vec();
        for line in 0..300 {
            chat.extend(format!("chat {line}\r\n").bytes());
        }
        chat.extend(b"\r\nready> \x1b[2A\r");
        host.feed(&chat);
        modes.observe(&chat);

        let bytes = host.replacement(&modes, HISTORY);
        viewer.feed(&bytes);
        assert_eq!(everything(&viewer), everything(&host));
        let text = String::from_utf8_lossy(&bytes);
        assert!(text.contains("\x1b[?25h"), "the cursor is shown again");
        assert!(text.contains("\x1b[?2004h"));
        assert!(text.ends_with("\x1b[?2026l"));
    }

    #[test]
    fn a_phone_gets_the_latest_lines_only() {
        let mut host = TerminalBuffer::new();
        for line in 0..6000 {
            host.feed(format!("chat {line}.\r\n").as_bytes());
        }
        let all = host.snapshot(&Modes::new(), HISTORY);
        assert!(String::from_utf8_lossy(&all).contains("chat 0."));
        let phone = host.snapshot(&Modes::new(), PHONE_HISTORY);
        let phone = String::from_utf8_lossy(&phone);
        assert_eq!(phone.matches("chat ").count(), PHONE_HISTORY + 23);
        assert!(phone.contains("chat 5999."));
    }

    #[test]
    fn an_update_left_unfinished_is_in_the_snapshot() {
        let mut host = TerminalBuffer::new();
        host.feed(b"before\r\n\x1b[?2026hinside");
        let shown = |host: &TerminalBuffer| {
            String::from_utf8_lossy(&host.snapshot(&Modes::new(), HISTORY)).contains("inside")
        };
        host.end_stale_update(Instant::now());
        assert!(!shown(&host), "the agent may still end it");
        host.end_stale_update(Instant::now() + std::time::Duration::from_secs(1));
        assert!(shown(&host));
        host.feed(b" and after");
        assert!(
            String::from_utf8_lossy(&host.snapshot(&Modes::new(), HISTORY))
                .contains("inside and after")
        );
    }
}
