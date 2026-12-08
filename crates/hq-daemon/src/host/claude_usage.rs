//! The hidden `/usage` read (`refresh-usage-on-activity` design D2): Claude Code runs in
//! a terminal no one sees, with only its project and local settings so the owner's
//! user-level hooks and status line stay out of it, in a folder Claude has already been
//! trusted with. Once it reports itself idle, `/usage` is typed, the output is drawn
//! into a terminal grid, and the screen's text is parsed. Claude is then hung up. A
//! folder-trust question is never answered: the read stops and counts as a failure.
//! Nothing read here is stored but the parsed numbers.

use std::io::Write;
use std::path::Path;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::{Config, Term};
use alacritty_terminal::vte::ansi::{Processor, StdSyncHandler};
use hq_signals::adapters;
use hq_signals::claude_usage::parse_usage_screen;
use hq_signals::quota::QuotaWindow;
use hq_signals::scanner::{PROGRAM_STATUS_SUPPORT_REPLY, ProgramState, Scanner, TerminalSignal};
use jiff::Zoned;
use portable_pty::{CommandBuilder, PtySize, native_pty_system};

/// Wide and tall enough that the whole usage block is on screen.
const COLUMNS: u16 = 120;
const ROWS: u16 = 80;
/// How long Claude may take to start and report itself idle.
const READY_WAIT: Duration = Duration::from_secs(20);
/// How long the `/usage` screen may take to show its numbers.
const SCREEN_WAIT: Duration = Duration::from_secs(12);
/// The per-model blocks come a moment after the first ones.
const SETTLE: Duration = Duration::from_millis(700);
const KEY_GAP: Duration = Duration::from_millis(15);
const EXIT_WAIT: Duration = Duration::from_secs(2);
/// Words of Claude Code's folder-trust question.
const TRUST_QUESTION: &str = "trust this folder";
/// The read's error when Claude Code asked to trust its folder; the owner can act on it.
pub(super) const TRUST_ASKED: &str =
    "Claude Code asked whether to trust the folder; Headquarter does not answer it";

pub(super) fn read_usage_screen(claude: &Path, folder: &Path) -> Result<Vec<QuotaWindow>, String> {
    let pair = native_pty_system()
        .openpty(PtySize {
            rows: ROWS,
            cols: COLUMNS,
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(|error| format!("cannot open a pseudo-terminal: {error}"))?;
    let mut command = CommandBuilder::new(claude);
    command.args(["--setting-sources", "project,local"]);
    command.cwd(folder);
    for marker in adapters::PARENT_SESSION_MARKERS {
        command.env_remove(marker);
    }
    command.env("TERM", "xterm-256color");
    command.env("CLAUDE_CODE_NO_FLICKER", "0");
    command.env("PATH", hq_discovery::shell::agent_path(claude));
    let mut child = pair
        .slave
        .spawn_command(command)
        .map_err(|error| format!("cannot start Claude Code: {error}"))?;
    drop(pair.slave);
    let (reader, writer) = match (pair.master.try_clone_reader(), pair.master.take_writer()) {
        (Ok(reader), Ok(writer)) => (reader, writer),
        (Err(error), _) => {
            drop(pair.master);
            reap_child(&mut child);
            return Err(format!("pty reader: {error}"));
        }
        (_, Err(error)) => {
            drop(pair.master);
            reap_child(&mut child);
            return Err(format!("pty writer: {error}"));
        }
    };

    let result = drive(reader, writer);

    // Hang Claude up; it saved nothing, so there is nothing to wait for.
    reap_child(&mut child);
    result
}

fn reap_child(child: &mut Box<dyn portable_pty::Child + Send + Sync>) {
    // portable-pty's Child::kill() waits only 200 ms before SIGKILL, bypassing EXIT_WAIT
    // and leaving Claude fullscreen crash strikes. Signal the PTY process group with SIGHUP
    // first so wrapper scripts and their child processes both observe EXIT_WAIT.
    if let Some(pid) = child.process_id() {
        super::hangup_group(pid);
    } else {
        let _ = child.clone_killer().kill();
    }
    let deadline = Instant::now() + EXIT_WAIT;
    while Instant::now() < deadline {
        if matches!(child.try_wait(), Ok(Some(_))) {
            return;
        }
        thread::sleep(Duration::from_millis(50));
    }
    if let Some(pid) = child.process_id() {
        super::force_kill_group(pid);
    }
    let _ = child.wait();
}

fn drive(
    mut reader: Box<dyn std::io::Read + Send>,
    mut writer: Box<dyn Write + Send>,
) -> Result<Vec<QuotaWindow>, String> {
    let (chunks_tx, chunks) = mpsc::channel::<Vec<u8>>();
    // Keeps reading after the read is done: an exiting process waits until its
    // terminal output has been read, so Claude would never finish exiting. The thread
    // ends when the terminal closes.
    thread::spawn(move || {
        let mut buffer = [0_u8; 16 * 1024];
        while let Ok(count) = reader.read(&mut buffer) {
            if count == 0 {
                break;
            }
            let _ = chunks_tx.send(buffer[..count].to_vec());
        }
    });
    let mut screen = Screen::new();
    let mut scanner = Scanner::new();
    let send = |writer: &mut Box<dyn Write + Send>, bytes: &[u8]| {
        let _ = writer.write_all(bytes);
        let _ = writer.flush();
    };

    // Until Claude reports itself idle, answering the terminal's questions on the way.
    let deadline = Instant::now() + READY_WAIT;
    let mut ready = false;
    while !ready {
        let chunk = match next(&chunks, deadline) {
            Next::Chunk(chunk) => chunk,
            Next::Timeout => return Err("Claude Code did not get ready in time".to_owned()),
            Next::Closed => return Err("Claude Code exited before reporting ready".to_owned()),
        };
        for signal in scanner.feed(&chunk) {
            match signal {
                TerminalSignal::ProgramStatusQuery => {
                    send(&mut writer, PROGRAM_STATUS_SUPPORT_REPLY);
                }
                TerminalSignal::ProgramStatus(status)
                    if status.id.is_none() && status.state == ProgramState::Idle =>
                {
                    ready = true;
                }
                _ => {}
            }
        }
        send(&mut writer, &screen.feed(&chunk));
        if screen.text().to_lowercase().contains(TRUST_QUESTION) {
            return Err(TRUST_ASKED.to_owned());
        }
    }

    for key in "/usage".bytes() {
        send(&mut writer, &[key]);
        thread::sleep(KEY_GAP);
    }
    thread::sleep(KEY_GAP * 10);
    send(&mut writer, b"\r");

    let deadline = Instant::now() + SCREEN_WAIT;
    let mut shown_at: Option<Instant> = None;
    loop {
        match next(&chunks, Instant::now() + Duration::from_millis(200)) {
            Next::Chunk(chunk) => {
                let _ = scanner.feed(&chunk);
                send(&mut writer, &screen.feed(&chunk));
            }
            Next::Timeout => {}
            Next::Closed => return parse_usage_screen(&screen.lines(), &Zoned::now()),
        }
        let parsed = parse_usage_screen(&screen.lines(), &Zoned::now());
        match (&parsed, shown_at) {
            (Ok(_), None) => shown_at = Some(Instant::now()),
            (Ok(_), Some(at)) if at.elapsed() >= SETTLE => return parsed,
            _ => {}
        }
        if Instant::now() >= deadline {
            return parsed;
        }
    }
}

enum Next {
    Chunk(Vec<u8>),
    Timeout,
    Closed,
}

fn next(chunks: &mpsc::Receiver<Vec<u8>>, deadline: Instant) -> Next {
    match chunks.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
        Ok(chunk) => Next::Chunk(chunk),
        Err(mpsc::RecvTimeoutError::Timeout) => Next::Timeout,
        Err(mpsc::RecvTimeoutError::Disconnected) => Next::Closed,
    }
}

/// The hidden terminal: Claude's output drawn into a grid, and the replies the terminal
/// owes it (cursor position and the like).
pub(super) struct Screen {
    term: Term<Replies>,
    processor: Processor<StdSyncHandler>,
    replies: Arc<Mutex<Vec<u8>>>,
    cols: u16,
    rows: u16,
}

#[derive(Clone)]
struct Replies(Arc<Mutex<Vec<u8>>>);

impl EventListener for Replies {
    fn send_event(&self, event: Event) {
        if let Event::PtyWrite(text) = event {
            self.0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .extend(text.into_bytes());
        }
    }
}

struct Size {
    cols: u16,
    rows: u16,
}

impl Dimensions for Size {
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

impl Screen {
    pub(super) fn new() -> Screen {
        Screen::with_size(COLUMNS, ROWS)
    }

    pub(super) fn with_size(cols: u16, rows: u16) -> Screen {
        let replies = Arc::new(Mutex::new(Vec::new()));
        let size = Size { cols, rows };
        Screen {
            term: Term::new(Config::default(), &size, Replies(Arc::clone(&replies))),
            processor: Processor::new(),
            replies,
            cols,
            rows,
        }
    }

    /// Draws `bytes` and returns what the terminal must answer.
    pub(super) fn feed(&mut self, bytes: &[u8]) -> Vec<u8> {
        self.processor.advance(&mut self.term, bytes);
        std::mem::take(
            &mut *self
                .replies
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        )
    }

    fn lines(&self) -> Vec<String> {
        let grid = self.term.grid();
        (0..usize::from(self.rows))
            .map(|row| {
                let line = &grid[Line(i32::try_from(row).unwrap_or(0))];
                (0..usize::from(self.cols))
                    .map(|column| line[Column(column)].c)
                    .collect::<String>()
                    .trim_end()
                    .to_owned()
            })
            .collect()
    }

    pub(super) fn text(&self) -> String {
        self.lines().join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_is_drawn_and_terminal_questions_are_answered() {
        let mut screen = Screen::new();
        let replies = screen.feed(b"Current session\r\n\x1b[2;30H15%used\x1b[6n");
        assert_eq!(screen.lines()[0], "Current session");
        assert!(screen.lines()[1].ends_with("15%used"));
        assert!(
            String::from_utf8_lossy(&replies).starts_with("\x1b["),
            "the cursor position is answered"
        );
    }
}
