//! One hosted agent session: its PTY, catch-up buffer, attached viewers, and status.
//! Terminal bytes live only in memory here and are never written to disk or the log.

use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use hq_protocol::{Frame, Holder, Response};
use hq_signals::event::{Agent, EventKind, NeedsReason};
use hq_signals::helpers::is_terminal_report;
use hq_signals::resources;
use hq_signals::scanner::ProgramStatus;
use hq_signals::status::{SessionTracker, Status};
use hq_signals::work::{BackgroundWork, WorkTracker};
use portable_pty::{ChildKiller, MasterPty, PtySize};

use crate::modes::Modes;
use crate::reprint::{Part, Reprint};
use crate::snapshot::TerminalBuffer;

const CATCH_UP_CHUNK: usize = 64 * 1024;
/// The longest a redraw keeps the agent's terminal one row short (fix-reattach-redraw).
const REDRAW_WAIT: Duration = Duration::from_millis(500);
/// How often a reprint being kept is checked for its end (fix-agy-reprint-on-open).
const REPRINT_CHECK: Duration = Duration::from_millis(20);
/// Screen/display erases: how full-screen TUIs start a repaint on resize.
const REPAINT_MARKERS: [&[u8]; 3] = [b"\x1b[2J", b"\x1b[J", b"\x1b[0J"];

/// A redraw in progress (fix-reattach-redraw): the size to restore once the agent has
/// repainted at one row fewer. Any later size change replaces it (`generation`).
#[derive(Default)]
struct Redraw {
    generation: u64,
    restore: Option<(u16, u16)>,
    repainted: bool,
}

const FOREIGN_LOG_EVERY_MS: u64 = 60_000;
const CONTINUATION_CHECK_EVERY_MS: u64 = 5_000;

/// The conversation a Claude Code session reports for, and whether its agent has said so
/// itself yet with a `SessionStart`.
struct Conversation {
    id: Option<String>,
    started: bool,
}

/// Whose a status report is (`Hosted::report_from`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Report {
    Own,
    /// This session's conversation is now the report's.
    Adopted,
    /// Another conversation's, carrying this session's launch environment.
    Foreign,
}

/// What a connection's writer thread sends to its client.
pub enum Outgoing {
    Frame(Frame),
    Close,
}

pub struct Viewer {
    pub id: u64,
    pub tx: Sender<Outgoing>,
    pub cols: u16,
    pub rows: u16,
    /// The paired phone this viewer is on, named by the remote gateway; `None` for a
    /// client on the computer (fix-terminal-in-use-elsewhere D2).
    pub device: Option<String>,
    /// The most scrollback lines it is sent.
    pub history: usize,
}

impl Viewer {
    fn send_output(&self, bytes: &[u8]) {
        for chunk in bytes.chunks(CATCH_UP_CHUNK) {
            let _ = self.tx.send(Outgoing::Frame(Frame::Output(chunk.to_vec())));
        }
    }
}

/// Tells every viewer which of them the terminal is sized for, each from its own side
/// (fix-terminal-in-use-elsewhere D1).
fn announce_in_use(viewers: &[Viewer], active: Option<u64>) {
    let Some(holder) = active.and_then(|id| viewers.iter().find(|viewer| viewer.id == id)) else {
        return;
    };
    for viewer in viewers {
        let seen = if viewer.id == holder.id {
            Holder::Here
        } else {
            match &holder.device {
                Some(name) => Holder::Phone { name: name.clone() },
                None => Holder::Computer,
            }
        };
        let _ = viewer
            .tx
            .send(Outgoing::Frame(Frame::response(&Response::InUse {
                holder: seen,
            })));
    }
}

/// Which viewer is in use, and the order viewers were used in (add-remote-gateway D6).
#[derive(Default)]
struct InUse {
    active: Option<u64>,
    /// Viewer ids, most recently used last.
    order: Vec<u64>,
}

impl InUse {
    fn use_viewer(&mut self, id: u64) {
        self.order.retain(|known| *known != id);
        self.order.push(id);
        self.active = Some(id);
    }
}

pub struct Hosted {
    log: Arc<crate::log::Log>,
    pub id: String,
    pub agent: Agent,
    pub cwd: String,
    pub started_at_ms: u64,
    /// The agent process id, so outside-session scans can leave it out.
    pub pid: Option<u32>,
    /// A session's shell rather than its agent: no status, index row or scans
    /// (add-session-shell-panel).
    pub shell: bool,
    writer: Mutex<Box<dyn Write + Send>>,
    master: Mutex<Box<dyn MasterPty + Send>>,
    killer: Mutex<Box<dyn ChildKiller + Send + Sync>>,
    buffer: Mutex<CatchUp>,
    viewers: Mutex<Vec<Viewer>>,
    /// Lock order: viewers, then in_use.
    in_use: Mutex<InUse>,
    redraw: Mutex<Redraw>,
    repainted: Condvar,
    tracker: Mutex<SessionTracker>,
    /// Work the agent runs in the background and plans it left for review
    /// (add-background-work-status).
    work: Mutex<WorkTracker>,
    reported: Mutex<Option<(Status, Option<NeedsReason>)>>,
    /// Set once a close has started, so a second request does nothing and the session
    /// leaves the sidebar whatever the agent's exit code.
    closing: AtomicBool,
    /// Whether the agent has reported its status itself (OSC 7501).
    program_status: AtomicBool,
    /// Whether the agent has reported anything itself, through OSC 7501 or a hook.
    has_spoken: AtomicBool,
    /// Whether the agent's own conversation id is known.
    pub conversation_known: Mutex<bool>,
    /// The Claude Code conversation this session reports for (fix-hook-session-match).
    /// Claude Code's own daemon can run other conversations with this session's launch
    /// environment; their reports are not this session's.
    conversation: Mutex<Conversation>,
    /// When a report from another conversation was last logged.
    foreign_logged_ms: Mutex<Option<u64>>,
    /// When the transcript was last read for a continuation (fix-claude-conversations D1).
    continuation_checked_ms: Mutex<Option<u64>>,
}

/// In-memory terminal grid and active modes for late attachers (`fix-inline-catchup-replay`).
struct CatchUp {
    term: TerminalBuffer,
    modes: Modes,
    reprint: Reprint,
    /// Whether the conversation had scrolled before the reprint being kept erased it.
    had_scrolled: bool,
}

impl CatchUp {
    fn feed(&mut self, bytes: &[u8]) {
        self.modes.observe(bytes);
        self.term.feed(bytes);
    }

    /// Follows the agent's terminal to a new size, before the agent hears of it. On the
    /// normal screen it may answer by printing its conversation again.
    fn resize(&mut self, cols: u16, rows: u16) {
        if self.term.size() == (cols.max(1), rows.max(1)) {
            return;
        }
        self.term.resize(cols, rows);
        if !self.modes.alternate_screen() {
            self.reprint.expect(Instant::now());
        }
    }
}

/// A poisoned lock only means another thread panicked mid-update; the data is
/// still the best state available, so keep serving.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub struct HostedParts {
    pub log: Arc<crate::log::Log>,
    pub id: String,
    pub agent: Agent,
    pub cwd: String,
    pub started_at_ms: u64,
    pub writer: Box<dyn Write + Send>,
    pub master: Box<dyn MasterPty + Send>,
    pub killer: Box<dyn ChildKiller + Send + Sync>,
    pub pid: Option<u32>,
    pub tracker: SessionTracker,
    pub conversation_known: bool,
    /// The Claude Code conversation the agent was launched on, when the launch names it.
    pub conversation: Option<String>,
    pub shell: bool,
}

pub struct StatusChange {
    pub status: Status,
    pub reason: Option<NeedsReason>,
    pub previous: Option<Status>,
    /// Whether the owner had prompted or typed since the agent started.
    pub engaged: bool,
}

impl StatusChange {
    /// Whether the agent did something. Reading a finished session, going idle, and an
    /// agent starting or resuming before the owner has typed (Codex loading a
    /// conversation, agy signing in) change the status too, but a row's age counts from
    /// the agent's last real change.
    pub fn is_activity(&self) -> bool {
        self.engaged
            && !matches!(
                (self.previous, self.status),
                (Some(Status::DoneUnread), Status::Done) | (_, Status::Inactive)
            )
    }
}

impl Hosted {
    pub fn new(parts: HostedParts) -> Hosted {
        Hosted {
            log: parts.log,
            id: parts.id,
            agent: parts.agent,
            cwd: parts.cwd,
            started_at_ms: parts.started_at_ms,
            pid: parts.pid,
            shell: parts.shell,
            writer: Mutex::new(parts.writer),
            master: Mutex::new(parts.master),
            killer: Mutex::new(parts.killer),
            buffer: Mutex::new(CatchUp {
                term: TerminalBuffer::new(),
                modes: Modes::new(),
                reprint: Reprint::default(),
                had_scrolled: false,
            }),
            viewers: Mutex::new(Vec::new()),
            in_use: Mutex::new(InUse::default()),
            redraw: Mutex::new(Redraw::default()),
            repainted: Condvar::new(),
            tracker: Mutex::new(parts.tracker),
            work: Mutex::new(WorkTracker::default()),
            reported: Mutex::new(None),
            closing: AtomicBool::new(false),
            program_status: AtomicBool::new(false),
            has_spoken: AtomicBool::new(false),
            conversation_known: Mutex::new(parts.conversation_known),
            conversation: Mutex::new(Conversation {
                id: parts.conversation,
                started: false,
            }),
            foreign_logged_ms: Mutex::new(None),
            continuation_checked_ms: Mutex::new(None),
        }
    }

    /// Whether a report from Claude Code `conversation` belongs to this session. `start`
    /// is the source of a `SessionStart` report. The agent's own first start names its
    /// conversation, which a resume can change, and `/clear` or `/compact` can change it
    /// again in place. Until then the launch's conversation, or the first one heard of when
    /// the launch named none, is the session's. Other agents' reports are always its own.
    pub fn report_from(&self, conversation: &str, start: Option<&str>) -> Report {
        if self.agent != Agent::Claude {
            return Report::Own;
        }
        let mut known = lock(&self.conversation);
        let restarted = match start {
            Some("clear" | "compact" | "resume" | "fork") => true,
            Some(_) => !known.started,
            None => false,
        };
        if start.is_some() && restarted {
            known.started = true;
        }
        match known.id.as_deref() {
            Some(id) if id == conversation => Report::Own,
            Some(_) if !restarted => Report::Foreign,
            _ => {
                known.id = Some(conversation.to_owned());
                Report::Adopted
            }
        }
    }

    /// The Claude Code conversation this session reports for, when known.
    pub fn conversation_id(&self) -> Option<String> {
        lock(&self.conversation).id.clone()
    }

    /// Claude Code carried this session's conversation on under `conversation`.
    pub fn continue_in(&self, conversation: &str) {
        lock(&self.conversation).id = Some(conversation.to_owned());
    }

    /// Whether to read the transcript for a continuation now: at most every few seconds,
    /// since a chatty other conversation would otherwise read it on every report.
    pub fn check_continuation_now(&self, now_ms: u64) -> bool {
        let mut last = lock(&self.continuation_checked_ms);
        if last.is_some_and(|at| now_ms.saturating_sub(at) < CONTINUATION_CHECK_EVERY_MS) {
            return false;
        }
        *last = Some(now_ms);
        true
    }

    /// Whether to log a report from another conversation now: at most once a minute, so a
    /// chatty one cannot fill the log.
    pub fn log_foreign_now(&self, now_ms: u64) -> bool {
        let mut last = lock(&self.foreign_logged_ms);
        if last.is_some_and(|at| now_ms.saturating_sub(at) < FOREIGN_LOG_EVERY_MS) {
            return false;
        }
        *last = Some(now_ms);
        true
    }

    pub fn write_to_agent(&self, bytes: &[u8]) {
        let mut writer = lock(&self.writer);
        let _ = writer.write_all(bytes);
        let _ = writer.flush();
    }

    /// Owner input from an attached client.
    /// Input from an attached viewer: typing puts that viewer in use; the terminal's own
    /// replies to the agent's queries do not.
    pub fn input_from(&self, viewer_id: u64, bytes: &[u8], now_ms: u64) {
        if !is_terminal_report(bytes) {
            self.focus(viewer_id);
        }
        self.input(bytes, now_ms);
    }

    /// The viewer brought the session to the front: the terminal takes its size.
    pub fn focus(&self, viewer_id: u64) {
        let new_size = {
            let viewers = lock(&self.viewers);
            let Some(viewer) = viewers.iter().find(|viewer| viewer.id == viewer_id) else {
                return;
            };
            let mut in_use = lock(&self.in_use);
            let was = in_use.active;
            in_use.use_viewer(viewer_id);
            let changed = was != Some(viewer_id);
            if changed {
                announce_in_use(&viewers, in_use.active);
            }
            changed.then_some((viewer.cols, viewer.rows))
        };
        if let Some((cols, rows)) = new_size {
            self.set_size(cols, rows);
        }
    }

    /// The paired phone the terminal is sized for, while a phone has it.
    pub fn phone_in_use(&self) -> Option<String> {
        let viewers = lock(&self.viewers);
        let active = lock(&self.in_use).active?;
        viewers
            .iter()
            .find(|viewer| viewer.id == active)
            .and_then(|viewer| viewer.device.clone())
    }

    pub fn input(&self, bytes: &[u8], now_ms: u64) {
        self.write_to_agent(bytes);
        if !is_terminal_report(bytes) {
            self.apply(EventKind::Seen, now_ms, "input");
        }
    }

    pub fn apply(&self, event: EventKind, now_ms: u64, source: &str) {
        self.update_tracker(source, |tracker| tracker.apply(event, now_ms));
    }

    fn update_tracker(&self, source: &str, update: impl FnOnce(&mut SessionTracker)) {
        let mut tracker = lock(&self.tracker);
        let previous = tracker.status();
        update(&mut tracker);
        let status = tracker.status();
        if previous != status && !self.shell {
            self.log.line(&format!(
                "status session={} from={previous:?} to={status:?} source={source}",
                self.id
            ));
        }
    }

    /// An event the agent reported with OSC 7501, which is trusted first.
    pub fn apply_program_status(&self, event: EventKind, now_ms: u64) {
        self.program_status.store(true, Ordering::SeqCst);
        self.has_spoken.store(true, Ordering::SeqCst);
        if self.agent == Agent::Claude && event == EventKind::ToolActivity {
            let background = !lock(&self.work).summary().is_empty();
            self.update_tracker("osc", |tracker| {
                tracker.reported_working(background, now_ms);
            });
        } else {
            self.apply(event, now_ms, "osc");
        }
    }

    /// Whether the agent has reported anything itself, through OSC 7501 or a hook: it
    /// is up (add-inactive-sessions D3).
    pub fn has_reported(&self) -> bool {
        self.has_spoken.load(Ordering::SeqCst)
    }

    /// An event from the agent's hooks. Once the agent reports its own status, tool
    /// hooks only supplement it: Claude Code can deliver a tool hook after its turn has
    /// ended, which must not mark the session working again. `SessionEnd` fires on
    /// in-process transitions (`/clear`, `/compact`, `/resume`, `/restart`) while the
    /// hosted PTY stays alive, so only `Host::on_exit` marks a hosted session inactive.
    pub fn apply_hook(&self, event: EventKind, now_ms: u64, source: &str) {
        self.has_spoken.store(true, Ordering::SeqCst);
        if event == EventKind::Ended {
            return;
        }
        if event == EventKind::ToolActivity && self.program_status.load(Ordering::SeqCst) {
            return;
        }
        self.apply(event, now_ms, source);
        if self.agent == Agent::Claude
            && matches!(
                event,
                EventKind::TurnComplete | EventKind::TurnFailed | EventKind::Interrupted
            )
        {
            self.update_tracker(source, SessionTracker::turn_ended);
        }
    }

    /// The conversation's own tool call, not a sub-agent's: its turn is going on, also when
    /// no prompt started it again (show-background-while-working D1).
    pub fn own_tool_call(&self, now_ms: u64, source: &str) {
        self.update_tracker(source, |tracker| tracker.turn_resumed(now_ms));
    }

    /// The owner looked at the session: what finished is read, nothing is asked.
    pub fn mark_viewed(&self) {
        self.update_tracker("view", SessionTracker::viewed);
    }

    pub fn status(&self) -> Status {
        lock(&self.tracker).status()
    }

    /// Marks the session as closing; false when a close had already started.
    pub fn begin_close(&self) -> bool {
        !self.closing.swap(true, Ordering::SeqCst)
    }

    pub fn closing(&self) -> bool {
        self.closing.load(Ordering::SeqCst)
    }

    /// A status report's part in background work. Returns whether what clients show changed.
    pub fn work_report(&self, status: &ProgramStatus, now_ms: u64) -> bool {
        self.change_work(now_ms, |work| work.program_status(self.agent, status))
    }

    /// Changes the background work, and tells the status when the last of it has ended.
    /// Returns what `change` does.
    fn change_work(&self, now_ms: u64, change: impl FnOnce(&mut WorkTracker) -> bool) -> bool {
        let (changed, ended) = {
            let mut work = lock(&self.work);
            let some = !work.summary().is_empty();
            let changed = change(&mut work);
            (changed, some && work.summary().is_empty())
        };
        if ended {
            self.update_tracker("background", |tracker| tracker.background_ended(now_ms));
        }
        changed
    }

    /// A Claude Code hook's part in background work: a background command's processes are
    /// the ones that appear under the agent during its call.
    pub fn work_hook(&self, raw: &serde_json::Value, now_ms: u64) -> bool {
        let pid = self.pid;
        self.change_work(now_ms, |work| {
            work.hook(raw, || pid.map(resources::descendants).unwrap_or_default())
        })
    }

    /// Drops background commands whose processes have exited.
    pub fn prune_work(&self, now_ms: u64) -> bool {
        let followed = {
            let work = lock(&self.work);
            if !work.follows_processes() {
                return false;
            }
            work.followed_processes()
        };
        let running = resources::running(&followed);
        self.change_work(now_ms, |work| work.prune(|pid| running.contains(&pid)))
    }

    pub fn set_subagents(&self, count: u16) -> bool {
        lock(&self.work).set_subagents(count)
    }

    pub fn set_agy_work(&self, subagents: u16, title: Option<String>, tasks: u16) -> bool {
        lock(&self.work).set_agy_work(subagents, title, tasks)
    }

    /// What runs in the background and whether a plan waits for review.
    pub fn work(&self) -> (BackgroundWork, bool) {
        let work = lock(&self.work);
        (work.summary(), work.review())
    }

    pub fn tick(&self, now_ms: u64) {
        self.update_tracker("output", |tracker| tracker.tick(now_ms));
    }

    /// The current status when it differs from the last one reported, with that
    /// earlier status.
    pub fn status_change(&self) -> Option<StatusChange> {
        let (current, engaged) = {
            let tracker = lock(&self.tracker);
            let status = tracker.status();
            let reason = (status == Status::NeedsYou)
                .then(|| tracker.needs_reason())
                .flatten();
            ((status, reason), tracker.engaged())
        };
        let mut reported = lock(&self.reported);
        if *reported == Some(current) {
            return None;
        }
        let previous = reported.replace(current).map(|(status, _)| status);
        Some(StatusChange {
            status: current.0,
            reason: current.1,
            previous,
            engaged,
        })
    }

    /// Records agent output in the host's in-memory terminal state for late attachers and
    /// forwards raw bytes to current viewers, except a reprint, which they get finished
    /// (fix-agy-reprint-on-open D3). Lock order is buffer, then viewers, here and in
    /// `attach`, so a viewer sees each byte exactly once.
    pub fn output(self: &Arc<Self>, bytes: &[u8]) {
        let mut buffer = lock(&self.buffer);
        for part in buffer.reprint.split(bytes, Instant::now()) {
            match part {
                Part::Show(bytes) => {
                    buffer.feed(bytes);
                    self.show(bytes);
                }
                Part::Begin => {
                    buffer.had_scrolled = buffer.term.scrolled();
                    let generation = buffer.reprint.generation();
                    let hosted = Arc::clone(self);
                    std::thread::spawn(move || hosted.finish_reprint(generation));
                }
                Part::Keep(bytes) => {
                    buffer.feed(bytes);
                    if buffer.term.scrolled() || !buffer.had_scrolled {
                        buffer.reprint.conversation_back(Instant::now());
                    }
                }
                Part::Ask(question) => self.show(&question),
                Part::Finish(cut) => {
                    self.show_screen(&buffer);
                    self.show(&cut);
                }
            }
        }
        drop(buffer);
        self.note_repaint(bytes);
    }

    fn show(&self, bytes: &[u8]) {
        for viewer in lock(&self.viewers).iter() {
            viewer.send_output(bytes);
        }
    }

    /// Replaces what every viewer shows with the host's screen and history.
    fn show_screen(&self, buffer: &CatchUp) {
        for viewer in lock(&self.viewers).iter() {
            viewer.send_output(&buffer.term.replacement(&buffer.modes, viewer.history));
        }
    }

    /// Shows a reprint once the agent pauses, or has printed for too long.
    fn finish_reprint(&self, generation: u64) {
        loop {
            let left = {
                let mut buffer = lock(&self.buffer);
                let Some(left) = buffer.reprint.time_left(generation, Instant::now()) else {
                    return;
                };
                if left.is_zero() {
                    buffer.reprint.end();
                    self.show_screen(&buffer);
                    return;
                }
                left
            };
            // In short steps: the time left shrinks once the conversation is back.
            std::thread::sleep(left.min(REPRINT_CHECK));
        }
    }

    /// While a redraw waits, the agent erasing its screen or display marks its repaint.
    fn note_repaint(&self, bytes: &[u8]) {
        let mut redraw = lock(&self.redraw);
        if redraw.restore.is_some()
            && !redraw.repainted
            && REPAINT_MARKERS
                .iter()
                .any(|marker| bytes.windows(marker.len()).any(|window| window == *marker))
        {
            redraw.repainted = true;
            self.repainted.notify_all();
        }
    }

    /// Adds a viewer, which is then in use: sends a clean VT snapshot of the host's terminal
    /// (only the modes for a full-screen agent), then has the agent draw at the viewer's size.
    pub fn attach(self: &Arc<Self>, viewer: Viewer) {
        let (cols, rows) = (viewer.cols, viewer.rows);
        let id = viewer.id;
        {
            // Hold the buffer lock while registering so no output falls between the
            // catch-up snapshot and live forwarding.
            let mut buffer = lock(&self.buffer);
            buffer.term.end_stale_update(Instant::now());
            // During a reprint the host's screen is unfinished; it goes to every viewer soon.
            if !buffer.reprint.keeping() {
                viewer.send_output(&buffer.term.snapshot(&buffer.modes, viewer.history));
            }
            let viewers = &mut *lock(&self.viewers);
            viewers.push(viewer);
            let mut in_use = lock(&self.in_use);
            in_use.use_viewer(id);
            announce_in_use(viewers, in_use.active);
        }
        self.draw_at(cols, rows);
        self.mark_viewed();
    }

    /// Removes a viewer. When it was in use, the most recently used viewer still attached
    /// takes over and the agent redraws at its size, so no screen is left misdrawn.
    pub fn detach(self: &Arc<Self>, viewer_id: u64) {
        let next = {
            let mut viewers = lock(&self.viewers);
            viewers.retain(|viewer| viewer.id != viewer_id);
            let mut in_use = lock(&self.in_use);
            in_use.order.retain(|known| *known != viewer_id);
            if in_use.active != Some(viewer_id) {
                None
            } else {
                let next = in_use
                    .order
                    .iter()
                    .rev()
                    .find_map(|id| viewers.iter().find(|viewer| viewer.id == *id))
                    .or_else(|| viewers.last());
                in_use.active = next.map(|viewer| viewer.id);
                announce_in_use(&viewers, in_use.active);
                next.map(|viewer| (viewer.cols, viewer.rows))
            }
        };
        if let Some((cols, rows)) = next {
            self.draw_at(cols, rows);
        }
    }

    /// A viewer's new size; it applies now only when that viewer is in use, and is kept
    /// for when it is (add-remote-gateway D6).
    pub fn resize(&self, viewer_id: u64, cols: u16, rows: u16) {
        let applies = {
            let mut viewers = lock(&self.viewers);
            let Some(viewer) = viewers.iter_mut().find(|viewer| viewer.id == viewer_id) else {
                return;
            };
            // The same size again changes nothing, and must not cut a redraw short.
            if (viewer.cols, viewer.rows) == (cols, rows) {
                return;
            }
            viewer.cols = cols;
            viewer.rows = rows;
            lock(&self.in_use)
                .active
                .is_none_or(|active| active == viewer_id)
        };
        if applies {
            self.set_size(cols, rows);
        }
    }

    /// Sizes the agent's terminal now, replacing any redraw in progress.
    /// Lock order (`redraw` -> `buffer` -> `master`) matches `redraw_at` and `finish_redraw`
    /// and resizes the host VT grid before `SIGWINCH` reaches the PTY.
    fn set_size(&self, cols: u16, rows: u16) {
        let mut redraw = lock(&self.redraw);
        redraw.generation += 1;
        redraw.restore = None;
        lock(&self.buffer).resize(cols, rows);
        let _ = lock(&self.master).resize(size(cols, rows));
        self.repainted.notify_all();
    }

    /// Gives the agent's terminal the size of a viewer that attached or took over. A
    /// full-screen agent must repaint, since viewers are sent only its modes. On the normal
    /// screen the snapshot is the screen, and an agent asked to repaint could print its whole
    /// conversation again, so its size changes only when it differs
    /// (fix-agy-reprint-on-open D1, D2).
    fn draw_at(self: &Arc<Self>, cols: u16, rows: u16) {
        let full_screen = lock(&self.buffer).modes.alternate_screen();
        if full_screen {
            self.redraw_at(cols, rows);
        } else {
            self.set_size(cols, rows);
        }
    }

    /// Makes the agent repaint at `cols` x `rows`, even when that is the size it has: one row
    /// fewer first, then the size again once the agent has repainted at the smaller size, or
    /// after `REDRAW_WAIT`. Both steps at once can reach a busy agent as no change at all,
    /// and it then never repaints (fix-reattach-redraw).
    fn redraw_at(self: &Arc<Self>, cols: u16, rows: u16) {
        let short_rows = rows.saturating_sub(1).max(1);
        let generation = {
            let mut redraw = lock(&self.redraw);
            redraw.generation += 1;
            redraw.restore = Some((cols, rows));
            redraw.repainted = false;
            lock(&self.buffer).resize(cols, short_rows);
            let _ = lock(&self.master).resize(size(cols, short_rows));
            self.repainted.notify_all();
            redraw.generation
        };
        let hosted = Arc::clone(self);
        std::thread::spawn(move || hosted.finish_redraw(generation));
    }

    fn finish_redraw(&self, generation: u64) {
        let deadline = Instant::now() + REDRAW_WAIT;
        let mut redraw = lock(&self.redraw);
        while redraw.generation == generation && !redraw.repainted {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            redraw = self
                .repainted
                .wait_timeout(redraw, left)
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .0;
        }
        if redraw.generation != generation {
            return;
        }
        if let Some((cols, rows)) = redraw.restore.take() {
            lock(&self.buffer).resize(cols, rows);
            let _ = lock(&self.master).resize(size(cols, rows));
        }
    }

    /// Tells viewers the agent ended and closes their attach.
    pub fn end_viewers(&self, exit_code: Option<u32>) {
        let ended = Response::Ended {
            session: self.id.clone(),
            exit_code,
        };
        let mut buffer = lock(&self.buffer);
        if buffer.reprint.keeping() {
            buffer.reprint.end();
            self.show_screen(&buffer);
        }
        for viewer in lock(&self.viewers).drain(..) {
            let _ = viewer.tx.send(Outgoing::Frame(Frame::response(&ended)));
        }
    }

    pub fn kill(&self) {
        let _ = lock(&self.killer).kill();
    }
}

fn size(cols: u16, rows: u16) -> PtySize {
    PtySize {
        rows: rows.max(1),
        cols: cols.max(1),
        pixel_width: 0,
        pixel_height: 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::log::Log;
    use hq_signals::status::Thresholds;
    use portable_pty::native_pty_system;

    fn dummy_claude(conversation: &str) -> Hosted {
        let pair = native_pty_system()
            .openpty(PtySize {
                rows: 24,
                cols: 80,
                pixel_width: 0,
                pixel_height: 0,
            })
            .unwrap();
        let writer = pair.master.take_writer().unwrap();
        #[derive(Debug)]
        struct NoopKiller;
        impl ChildKiller for NoopKiller {
            fn kill(&mut self) -> std::io::Result<()> {
                Ok(())
            }
            fn clone_killer(&self) -> Box<dyn ChildKiller + Send + Sync> {
                Box::new(NoopKiller)
            }
        }
        Hosted::new(HostedParts {
            log: Arc::new(Log::open(
                std::env::temp_dir().join(format!("hq-session-test-{}.log", std::process::id())),
            )),
            id: "sess-1".into(),
            agent: Agent::Claude,
            cwd: "/w".into(),
            started_at_ms: 1000,
            writer,
            master: pair.master,
            killer: Box::new(NoopKiller),
            pid: None,
            tracker: SessionTracker::new(true, Thresholds::default(), 1000),
            conversation_known: true,
            conversation: Some(conversation.into()),
            shell: false,
        })
    }

    #[test]
    fn hook_session_end_does_not_mark_live_hosted_session_inactive() {
        let hosted = dummy_claude("conv-1");
        hosted.apply_program_status(EventKind::PromptSubmitted, 1100);
        assert_eq!(hosted.status(), Status::Working);
        hosted.apply_hook(EventKind::TurnComplete, 1200, "hook:Stop");
        assert_eq!(hosted.status(), Status::DoneUnread);
        // In-process /resume or /restart fires SessionEnd while the PTY stays alive.
        hosted.apply_hook(EventKind::Ended, 1300, "hook:SessionEnd");
        assert_ne!(hosted.status(), Status::Inactive);
        // Real process exit still marks the session inactive.
        hosted.apply(EventKind::Ended, 1400, "process");
        assert_eq!(hosted.status(), Status::Inactive);
    }

    #[test]
    fn report_from_adopts_resume_and_fork_transitions() {
        let hosted = dummy_claude("conv-1");
        assert_eq!(hosted.report_from("conv-1", Some("startup")), Report::Own);
        assert_eq!(
            hosted.report_from("conv-other", None),
            Report::Foreign,
            "unrelated conversation without restart source is foreign"
        );
        assert_eq!(
            hosted.report_from("conv-2", Some("resume")),
            Report::Adopted
        );
        assert_eq!(hosted.conversation_id().as_deref(), Some("conv-2"));
        assert_eq!(hosted.report_from("conv-3", Some("fork")), Report::Adopted);
        assert_eq!(hosted.conversation_id().as_deref(), Some("conv-3"));
    }
}
