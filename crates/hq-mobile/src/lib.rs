//! The phone's core (add-android-app D1): pairing, the computers it knows, the connection
//! to the computer on screen, home as the desktop arranges it, and open terminals. The
//! Android app draws and handles the phone's lifecycle. Calls block, so the app makes
//! them off its main thread. The app reads `version()` each frame and takes a new
//! snapshot when it moves. Nothing calls back into Kotlin.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use hq_protocol::notifications::{self, NotifySettings, PendingReplies};
use hq_protocol::{AgentUsage, Frame, GroupInfo, Holder, Request, Response, SessionInfo};
use hq_remote::PairingCode;
use hq_signals::status::Status;
use iroh::SecretKey;
use iroh::endpoint::Connection;
use tokio::sync::oneshot;

mod computers;
mod link;
mod mirror;
mod terminal;

use computers::{Computer, Computers};
use link::{Command, Link};
pub use mirror::{GroupRows, Home, PastConversation, Row, RowStatus, UsageMeter};
use terminal::{Dragged, OutgoingBatch, Terminal};
pub use terminal::{Key, Paint, Screen, Span};

uniffi::setup_scaffolding!();

/// How long a request may wait for the host's answer.
const ANSWER_WAIT: Duration = Duration::from_secs(15);
/// Largest single `Frame::Input` chunk sent from the phone (well under `MAX_PAYLOAD`).
const INPUT_CHUNK: usize = 64 * 1024;

#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum MobileError {
    /// Something failed. `reason` is for the owner.
    #[error("{reason}")]
    Failed { reason: String },
    /// The computer refused, such as a pairing code that no longer works.
    #[error("{reason}")]
    Refused { reason: String },
    #[error("not connected to the computer")]
    NotConnected,
}

fn failed(reason: impl ToString) -> MobileError {
    MobileError::Failed {
        reason: reason.to_string(),
    }
}

/// Backspace (DEL, as terminals send it) `erase` times, then the text.
fn edit_bytes(erase: u32, text: &str) -> Vec<u8> {
    let mut bytes = vec![0x7f; erase as usize];
    bytes.extend_from_slice(text.as_bytes());
    bytes
}

/// Where the connection to the computer on screen stands.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum LinkStatus {
    /// No computer paired yet.
    NoComputer,
    /// The app is away. Nothing is connected.
    Off,
    Connecting,
    Connected,
    /// Lost. Retrying since `since_ms` (Unix milliseconds).
    Reconnecting {
        since_ms: u64,
        attempts: u32,
    },
    /// The computer refused this phone: it was removed there.
    NotKnown,
    /// The computer's Headquarter is older than this app speaks.
    ComputerTooOld {
        version: String,
    },
    /// The computer's Headquarter is newer than this app speaks.
    AppTooOld {
        version: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ComputerInfo {
    pub id: String,
    pub name: String,
    pub relay: Option<String>,
    pub paired_at: u64,
    pub last_seen_at: Option<u64>,
    pub selected: bool,
}

/// A notification event for the Android app to display, clear, or stand down on
/// (add-phone-notifications D2-D4). Held in memory only; never persisted or logged.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum PhoneAlert {
    Notify {
        computer_id: String,
        computer_name: String,
        session_id: String,
        title: String,
        body: String,
    },
    Clear {
        computer_id: String,
        session_id: String,
    },
    StandDown {
        computer_id: String,
    },
}

/// What a response from the host was.
pub(crate) enum Taken {
    Change,
    /// A change that makes the open session read: the link tells the host.
    Read(String),
    /// The answer to the oldest request.
    Answer(Box<Response>),
}

/// What a terminal on the phone shows.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Open {
    session: String,
    shell: bool,
    cols: u16,
    rows: u16,
}

/// Quiet time after the last scroll batch before logging a drag's timing summary
/// (fix-phone-scroll-latency D4).
const SCROLL_LOG_IDLE: Duration = Duration::from_secs(1);

/// Timings collected during one drag on a full-screen agent, logged once the drag settles
/// without any session name, input or output (fix-phone-scroll-latency D4).
#[derive(Debug, Default)]
struct DragStats {
    batches: usize,
    answers_ms: Vec<u64>,
    deepest: usize,
    path: &'static str,
}

impl DragStats {
    fn record_sent(&mut self, depth: usize, path: &'static str) {
        self.batches += 1;
        self.deepest = self.deepest.max(depth);
        self.path = path;
    }

    fn record_answer(&mut self, rtt: Duration) {
        self.answers_ms.push(rtt.as_millis() as u64);
    }

    fn format_line(&self) -> Option<String> {
        if self.batches == 0 {
            return None;
        }
        let mut sorted = self.answers_ms.clone();
        sorted.sort_unstable();
        let median = if sorted.is_empty() {
            0
        } else {
            let mid = sorted.len() / 2;
            if sorted.len() % 2 == 1 {
                sorted[mid]
            } else {
                (sorted[mid - 1] + sorted[mid]) / 2
            }
        };
        let max = sorted.last().copied().unwrap_or(0);
        let path = if self.path.is_empty() {
            "unknown"
        } else {
            self.path
        };
        Some(format!(
            "scroll batches={} answer_ms median={median} max={max} deepest={} path={path}",
            self.batches, self.deepest
        ))
    }
}

struct State {
    computers: Computers,
    /// Monotonic id of the active `Link`, fencing stale callbacks from stopping links.
    link_id: u64,
    link: LinkStatus,
    mirror: mirror::Mirror,
    /// When the mirror was last known to be current (Unix milliseconds).
    current_at: Option<u64>,
    connection: Option<Connection>,
    open: Option<Open>,
    /// Incremented on every open/reopen/close so stale scroll tasks never touch a newer
    /// terminal.
    open_gen: u64,
    terminal: Option<Terminal>,
    /// The open session's agent exited.
    ended: bool,
    /// The client the open terminal is sized for, once the host says
    /// (fix-terminal-in-use-elsewhere D1).
    holder: Option<Holder>,
    /// The owner looks at the open terminal: replies arriving there are read.
    watching: bool,
    /// An image on its way to the computer (add-image-upload D6).
    sending: Option<Sending>,
    /// Connection events and link timings for the app's log, oldest first, until the app takes
    /// them (fix-phone-scroll-link D1, fix-phone-scroll-latency D4).
    link_log: VecDeque<String>,
    /// Scroll timing summary for the active drag (D4).
    drag_stats: DragStats,
    /// Generation of the active drag flush timer so only one 1 s sleep runs at a time.
    drag_timer_gen: u64,
    drag_timer: Option<tokio::task::AbortHandle>,
    /// Whether this phone is the connected host's last device used (add-phone-notifications D1).
    last_device_here: bool,
    /// Whether the Android app is in the background (uses `visible = false` and 60 s backoff).
    backgrounded: bool,
    /// Deferred `Request::Interact` to flush once a dialling link finishes connecting.
    want_interact: bool,
    /// Which alert kinds are enabled (mirrors Android Settings).
    notify_settings: NotifySettings,
    /// Replies waiting for their 10 s quiet window before notifying.
    pending_replies: PendingReplies,
    /// Sessions currently notified on the phone, cleared when resolved or read.
    notified_sessions: HashSet<String>,
    /// Latest `start_error.at` already told per computer id (in memory only).
    start_failures_told: HashMap<String, u64>,
    /// Pending alert actions for Android, oldest first, until `take_alerts()` drains them.
    alerts: VecDeque<PhoneAlert>,
}

/// The connection events kept while the app is away; older ones are dropped.
const LINK_LOG_KEPT: usize = 32;
/// Maximum queued alerts kept in memory if Android stops draining them.
const ALERTS_KEPT: usize = 64;

/// How far an image being sent has got, in bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct Sending {
    pub sent: u64,
    pub total: u64,
}

pub(crate) struct Shared {
    folder: PathBuf,
    version: AtomicU64,
    /// Wakes `wait_change` when `version` moves. The mutex guards nothing else.
    moved: (Mutex<()>, Condvar),
    state: Mutex<State>,
    /// Moves when Android says the phone's network changed (fix-phone-link-and-screen D1).
    network: tokio::sync::watch::Sender<u64>,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn changed(&self) {
        // Moving the counter under the lock means a waiter cannot miss it between its
        // check and its wait.
        let _moving = self
            .moved
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        self.version.fetch_add(1, Ordering::SeqCst);
        self.moved.1.notify_all();
    }

    pub(crate) fn computer(&self, id: &str) -> Option<Computer> {
        self.lock()
            .computers
            .list
            .iter()
            .find(|known| known.id == id)
            .cloned()
    }

    /// Keeps a connection event for the app's log: how a link was made or ended, never
    /// content.
    pub(crate) fn note_link(&self, line: String) {
        let mut state = self.lock();
        if state.link_log.len() == LINK_LOG_KEPT {
            state.link_log.pop_front();
        }
        state.link_log.push_back(line);
    }

    pub(crate) fn is_current_link(&self, link_id: u64) -> bool {
        self.lock().link_id == link_id
    }

    pub(crate) fn set_link(&self, link_id: u64, status: LinkStatus) {
        let mut state = self.lock();
        if state.link_id != link_id {
            return;
        }
        state.link = status;
        drop(state);
        self.changed();
    }

    /// The gateway's welcome: the computer's current name and relay (D4).
    pub(crate) fn welcomed(&self, link_id: u64, id: &str, name: String, relay: Option<String>) {
        let snapshot = {
            let mut state = self.lock();
            if state.link_id != link_id {
                return;
            }
            if let Some(computer) = state.computers.get_mut(id) {
                computer.name = name;
                if relay.is_some() {
                    computer.relay = relay;
                }
                computer.last_seen_at = Some(hq_signals::now_ms());
            }
            state.computers.clone()
        };
        // Save off the state lock so disk I/O never stalls UI reads.
        let _ = snapshot.save(&self.folder);
        self.changed();
    }

    pub(crate) fn is_backgrounded(&self) -> bool {
        self.lock().backgrounded
    }

    pub(crate) fn wants_interact(&self) -> bool {
        self.lock().want_interact
    }

    pub(crate) fn next_reply_deadline(&self) -> Option<Instant> {
        self.lock().pending_replies.next_deadline()
    }

    fn push_alert(state: &mut State, alert: PhoneAlert) {
        if state.alerts.len() == ALERTS_KEPT {
            state.alerts.pop_front();
        }
        state.alerts.push_back(alert);
    }

    fn computer_name(state: &State, computer_id: &str) -> String {
        state
            .computers
            .list
            .iter()
            .find(|computer| computer.id == computer_id)
            .map(|computer| computer.name.clone())
            .unwrap_or_else(|| "Computer".to_owned())
    }

    fn is_watched(state: &State, session_id: &str) -> bool {
        state.watching
            && !state.backgrounded
            && state
                .open
                .as_ref()
                .is_some_and(|open| open.session == session_id)
    }

    pub(crate) fn listed(
        &self,
        link_id: u64,
        computer_id: &str,
        sessions: Vec<SessionInfo>,
        groups: Vec<GroupInfo>,
    ) {
        let mut state = self.lock();
        if state.link_id != link_id {
            return;
        }
        // Initial listing after connect/reconnect never fires retroactive alerts, but it
        // clears stale notifications for sessions resolved while disconnected.
        let still_alertable: HashSet<&str> = sessions
            .iter()
            .filter(|session| {
                session.in_sidebar
                    && session.external.is_none()
                    && matches!(session.status, Status::NeedsYou | Status::DoneUnread)
            })
            .map(|session| session.id.as_str())
            .collect();
        let cleared: Vec<String> = state
            .notified_sessions
            .iter()
            .filter(|id| !still_alertable.contains(id.as_str()))
            .cloned()
            .collect();
        for session_id in cleared {
            state.notified_sessions.remove(&session_id);
            Self::push_alert(
                &mut state,
                PhoneAlert::Clear {
                    computer_id: computer_id.to_owned(),
                    session_id,
                },
            );
        }
        // Seed start-failure watermark on first listing for this computer so connecting
        // never replays older errors.
        let latest_failure = sessions
            .iter()
            .filter(|session| session.in_sidebar)
            .filter_map(|session| session.start_error.as_ref().map(|error| error.at))
            .max()
            .unwrap_or(0);
        state
            .start_failures_told
            .entry(computer_id.to_owned())
            .or_insert(latest_failure);
        state.pending_replies.clear();
        state.mirror.sessions = sessions;
        state.mirror.groups = groups;
        drop(state);
        self.changed();
    }

    /// Announces any settled replies whose 10 s quiet window has elapsed.
    pub(crate) fn flush_due_alerts(&self, now: Instant) {
        let mut state = self.lock();
        let due = state.pending_replies.due(now);
        if due.is_empty() || !state.last_device_here {
            return;
        }
        let Some(computer_id) = state.computers.selected.clone() else {
            return;
        };
        let computer_name = Self::computer_name(&state, &computer_id);
        let host_tag = (state.computers.list.len() > 1).then_some(computer_name.as_str());
        let mut emitted = false;
        for id in due {
            let watched = Self::is_watched(&state, &id);
            let Some(session) = state.mirror.session(&id) else {
                continue;
            };
            if let Some(notice) = notifications::replied(session, watched, state.notify_settings) {
                let notice = notice.on_host(host_tag);
                state.notified_sessions.insert(id.clone());
                Self::push_alert(
                    &mut state,
                    PhoneAlert::Notify {
                        computer_id: computer_id.clone(),
                        computer_name: computer_name.clone(),
                        session_id: notice.tag,
                        title: notice.title,
                        body: notice.body,
                    },
                );
                emitted = true;
            }
        }
        drop(state);
        if emitted {
            self.changed();
        }
    }

    pub(crate) fn usage(&self, link_id: u64, agents: Vec<AgentUsage>) {
        let mut state = self.lock();
        if state.link_id != link_id {
            return;
        }
        state.mirror.usage = agents;
        drop(state);
        self.changed();
    }

    fn set_sending(&self, sending: Option<Sending>) {
        self.lock().sending = sending;
        self.changed();
    }

    pub(crate) fn connected(&self, link_id: u64, connection: Connection) {
        let mut state = self.lock();
        if state.link_id != link_id {
            return;
        }
        state.connection = Some(connection);
        state.link = LinkStatus::Connected;
        state.current_at = Some(hq_signals::now_ms());
        drop(state);
        self.changed();
    }

    /// Flushes any accumulated scroll timing summary into `link_log` (D4).
    pub(crate) fn flush_drag_stats(&self) {
        let mut state = self.lock();
        if let Some(handle) = state.drag_timer.take() {
            handle.abort();
        }
        let line = state.drag_stats.format_line();
        state.drag_stats = DragStats::default();
        if let Some(line) = line {
            if state.link_log.len() == LINK_LOG_KEPT {
                state.link_log.pop_front();
            }
            state.link_log.push_back(line);
        }
    }

    /// `connection` ended. A link stopping while a newer one connects leaves the newer alone.
    pub(crate) fn disconnected(&self, link_id: u64, connection: &Connection) {
        let mut state = self.lock();
        if state.link_id != link_id {
            return;
        }
        let current = state
            .connection
            .as_ref()
            .is_some_and(|known| known.stable_id() == connection.stable_id());
        if !current {
            return;
        }
        if let Some(handle) = state.drag_timer.take() {
            handle.abort();
        }
        let drag_line = state.drag_stats.format_line();
        state.drag_stats = DragStats::default();
        if let Some(line) = drag_line {
            if state.link_log.len() == LINK_LOG_KEPT {
                state.link_log.pop_front();
            }
            state.link_log.push_back(line);
        }
        state.connection = None;
        if state.link == LinkStatus::Connected {
            state.current_at = Some(hq_signals::now_ms());
        }
        drop(state);
        self.changed();
    }

    /// The terminal to reattach after a reconnect, started afresh: the host replays its
    /// catch-up.
    pub(crate) fn reopen(&self, link_id: u64) -> Option<Open> {
        let mut state = self.lock();
        if state.link_id != link_id {
            return None;
        }
        let open = state.open.clone()?;
        state.open_gen = state.open_gen.wrapping_add(1);
        state.terminal = Some(Terminal::new(open.cols, open.rows));
        state.ended = false;
        state.holder = None;
        Some(open)
    }

    /// Marks the open session ended when reattaching reports it is no longer live.
    pub(crate) fn mark_ended(&self, link_id: u64, session: &str) {
        let mut state = self.lock();
        if state.link_id != link_id {
            return;
        }
        if state
            .open
            .as_ref()
            .is_some_and(|open| open.session == session)
        {
            state.ended = true;
            drop(state);
            self.changed();
        }
    }

    /// Takes in a response from the host. Changes update the mirror. Anything else is the
    /// answer to the oldest request.
    pub(crate) fn take_in(&self, link_id: u64, computer_id: &str, response: Response) -> Taken {
        self.take_in_at(link_id, computer_id, response, Instant::now())
    }

    pub(crate) fn take_in_at(
        &self,
        link_id: u64,
        computer_id: &str,
        response: Response,
        now: Instant,
    ) -> Taken {
        let mut state = self.lock();
        if state.link_id != link_id {
            return Taken::Change;
        }
        match response {
            Response::SessionChanged { session } => {
                let previous = state.mirror.session(&session.id).cloned();
                let watched = Self::is_watched(&state, &session.id);
                // A reply that arrives while the owner watches it in the foreground is
                // read right away, as on the desktop.
                let read = watched
                    && session.status == Status::DoneUnread
                    && state
                        .open
                        .as_ref()
                        .is_some_and(|open| open.session == session.id && !open.shell);
                let id = session.id.clone();

                // Dismiss any active notification once the session is read, working,
                // ended, watched, or removed from the sidebar.
                let still_alertable = session.in_sidebar
                    && session.external.is_none()
                    && !watched
                    && matches!(session.status, Status::NeedsYou | Status::DoneUnread);
                if !still_alertable && state.notified_sessions.remove(&id) {
                    Self::push_alert(
                        &mut state,
                        PhoneAlert::Clear {
                            computer_id: computer_id.to_owned(),
                            session_id: id.clone(),
                        },
                    );
                }

                if state.last_device_here {
                    let computer_name = Self::computer_name(&state, computer_id);
                    let host_tag =
                        (state.computers.list.len() > 1).then_some(computer_name.as_str());
                    if let Some(notice) = notifications::notice(
                        previous.as_ref(),
                        &session,
                        watched,
                        state.notify_settings,
                    ) {
                        let notice = notice.on_host(host_tag);
                        state.notified_sessions.insert(id.clone());
                        Self::push_alert(
                            &mut state,
                            PhoneAlert::Notify {
                                computer_id: computer_id.to_owned(),
                                computer_name: computer_name.clone(),
                                session_id: notice.tag,
                                title: notice.title,
                                body: notice.body,
                            },
                        );
                    }
                    let settings = state.notify_settings;
                    state
                        .pending_replies
                        .track(previous.as_ref(), &session, settings, now);
                    if let Some(error) = &session.start_error
                        && session.in_sidebar
                    {
                        let told = state
                            .start_failures_told
                            .get(computer_id)
                            .copied()
                            .unwrap_or(0);
                        if error.at > told {
                            state
                                .start_failures_told
                                .insert(computer_id.to_owned(), error.at);
                            let enabled =
                                state.notify_settings.needs_you || state.notify_settings.replied;
                            if enabled {
                                for notice in notifications::start_failures(
                                    std::slice::from_ref(&session),
                                    told,
                                ) {
                                    let notice = notice.on_host(host_tag);
                                    state.notified_sessions.insert(id.clone());
                                    Self::push_alert(
                                        &mut state,
                                        PhoneAlert::Notify {
                                            computer_id: computer_id.to_owned(),
                                            computer_name: computer_name.clone(),
                                            session_id: notice.tag,
                                            title: notice.title,
                                            body: notice.body,
                                        },
                                    );
                                }
                            }
                        }
                    }
                } else {
                    state.pending_replies.clear();
                }

                state.mirror.session_changed(session);
                drop(state);
                self.changed();
                match read {
                    true => Taken::Read(id),
                    false => Taken::Change,
                }
            }
            Response::LastDevice { here } => {
                let was_here = state.last_device_here;
                state.last_device_here = here;
                if here || state.link == LinkStatus::Connected {
                    state.want_interact = false;
                }
                if !here {
                    state.pending_replies.clear();
                    state.notified_sessions.clear();
                    if was_here || state.backgrounded {
                        Self::push_alert(
                            &mut state,
                            PhoneAlert::StandDown {
                                computer_id: computer_id.to_owned(),
                            },
                        );
                        if state.link_log.len() == LINK_LOG_KEPT {
                            state.link_log.pop_front();
                        }
                        state
                            .link_log
                            .push_back("last device moved elsewhere".to_owned());
                    }
                }
                drop(state);
                self.changed();
                Taken::Change
            }
            Response::GroupsChanged { groups } => {
                state.mirror.groups = groups;
                drop(state);
                self.changed();
                Taken::Change
            }
            Response::UsageChanged { agents } => {
                state.mirror.usage = agents;
                drop(state);
                self.changed();
                Taken::Change
            }
            Response::DetailsChanged { .. } | Response::RemoteWelcome { .. } => Taken::Change,
            Response::InUse { holder } => {
                if state.open.is_some() {
                    state.holder = Some(holder);
                }
                drop(state);
                self.changed();
                Taken::Change
            }
            Response::Ended { session, .. } => {
                if state
                    .open
                    .as_ref()
                    .is_some_and(|open| open.session == session)
                {
                    state.ended = true;
                }
                drop(state);
                self.changed();
                Taken::Change
            }
            answer => Taken::Answer(Box::new(answer)),
        }
    }

    /// When the open terminal must show an update its agent has not ended.
    pub(crate) fn update_ends(&self) -> Option<Instant> {
        self.lock().terminal.as_ref()?.update_ends()
    }

    /// Shows such an update once it is due. Returns the terminal's replies.
    pub(crate) fn end_stale_update(&self, now: Instant) -> Vec<u8> {
        let ended = self
            .lock()
            .terminal
            .as_mut()
            .and_then(|terminal| terminal.end_stale_update(now));
        if ended.is_some() {
            self.changed();
        }
        ended.unwrap_or_default()
    }

    /// Feeds output to the open terminal. Returns its replies.
    pub(crate) fn output(&self, link_id: u64, bytes: &[u8]) -> Vec<u8> {
        let mut state = self.lock();
        if state.link_id != link_id {
            return Vec::new();
        }
        let replies = match state.terminal.as_mut() {
            Some(terminal) => terminal.feed(bytes),
            None => Vec::new(),
        };
        drop(state);
        self.changed();
        replies
    }
}

/// A new key for this phone, made once on first launch. The app keeps it encrypted by
/// the Android Keystore and gives it to [`Phone::new`] on each start (D2).
#[uniffi::export]
pub fn new_phone_key() -> Vec<u8> {
    SecretKey::generate().to_bytes().to_vec()
}

#[derive(uniffi::Object)]
pub struct Phone {
    // Dropped before `runtime` so active links abort cleanly while the runtime still lives.
    link: Mutex<Option<Link>>,
    shared: Arc<Shared>,
    key: SecretKey,
    runtime: tokio::runtime::Runtime,
}

impl Drop for Phone {
    fn drop(&mut self) {
        self.disconnect();
    }
}

impl Phone {
    fn link_tx(&self) -> Result<tokio::sync::mpsc::UnboundedSender<Command>, MobileError> {
        self.link
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
            .map(|link| link.tx.clone())
            .ok_or(MobileError::NotConnected)
    }

    /// Sends a request and waits for the host's answer. An error answer is an `Err`.
    fn ask(&self, request: Request) -> Result<Response, MobileError> {
        let tx = self.link_tx()?;
        let (answer, wait) = oneshot::channel();
        tx.send(Command::Ask { request, answer })
            .map_err(|_| MobileError::NotConnected)?;
        let response = self.runtime.block_on(async {
            tokio::time::timeout(ANSWER_WAIT, wait)
                .await
                .map_err(|_| failed("the computer did not answer in time"))?
                .map_err(|_| MobileError::NotConnected)
        })?;
        match response {
            Response::Error { message, .. } => Err(failed(message)),
            response => Ok(response),
        }
    }

    fn tell(&self, command: Command) {
        if let Ok(tx) = self.link_tx() {
            let _ = tx.send(command);
        }
    }

    fn open_terminal(&self, open: Open) -> Result<(), MobileError> {
        let request = match open.shell {
            true => Request::AttachShell {
                session: open.session.clone(),
                cols: open.cols,
                rows: open.rows,
            },
            false => Request::Attach {
                session: open.session.clone(),
                cols: open.cols,
                rows: open.rows,
            },
        };
        {
            let mut state = self.shared.lock();
            state.open_gen = state.open_gen.wrapping_add(1);
            state.terminal = Some(Terminal::new(open.cols, open.rows));
            state.open = Some(open.clone());
            state.ended = false;
            state.holder = None;
            state.watching = true;
            if state.notified_sessions.remove(&open.session)
                && let Some(computer_id) = state.computers.selected.clone()
            {
                Shared::push_alert(
                    &mut state,
                    PhoneAlert::Clear {
                        computer_id,
                        session_id: open.session.clone(),
                    },
                );
            }
        }
        if let Err(error) = self.ask(request) {
            let mut state = self.shared.lock();
            state.terminal = None;
            state.open = None;
            return Err(error);
        }
        let unread = !open.shell
            && self
                .shared
                .lock()
                .mirror
                .session(&open.session)
                .is_some_and(|session| session.status == Status::DoneUnread);
        if unread {
            let _ = self.ask(Request::Seen {
                session: open.session,
            });
        }
        self.shared.changed();
        Ok(())
    }
}

#[uniffi::export]
impl Phone {
    /// The phone's core with its key and the app's private folder.
    #[uniffi::constructor]
    pub fn new(key: Vec<u8>, folder: String) -> Result<Arc<Phone>, MobileError> {
        let bytes: [u8; 32] = key
            .try_into()
            .map_err(|_| failed("the phone's key is damaged"))?;
        let folder = PathBuf::from(folder);
        let computers = Computers::load(&folder).map_err(failed)?;
        let link = match computers.selected() {
            Some(_) => LinkStatus::Off,
            None => LinkStatus::NoComputer,
        };
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .thread_name("hq-mobile")
            .build()
            .map_err(failed)?;
        Ok(Arc::new(Phone {
            link: Mutex::new(None),
            shared: Arc::new(Shared {
                folder,
                version: AtomicU64::new(0),
                network: tokio::sync::watch::Sender::new(0),
                moved: (Mutex::new(()), Condvar::new()),
                state: Mutex::new(State {
                    computers,
                    link_id: 0,
                    link,
                    mirror: mirror::Mirror::default(),
                    current_at: None,
                    connection: None,
                    open: None,
                    open_gen: 0,
                    terminal: None,
                    ended: false,
                    holder: None,
                    watching: false,
                    sending: None,
                    link_log: VecDeque::new(),
                    drag_stats: DragStats::default(),
                    drag_timer_gen: 0,
                    drag_timer: None,
                    last_device_here: false,
                    backgrounded: false,
                    want_interact: false,
                    notify_settings: NotifySettings {
                        needs_you: false,
                        replied: false,
                    },
                    pending_replies: PendingReplies::default(),
                    notified_sessions: HashSet::new(),
                    start_failures_told: HashMap::new(),
                    alerts: VecDeque::new(),
                }),
            }),
            key: SecretKey::from_bytes(&bytes),
            runtime,
        }))
    }

    /// Moves whenever anything below changes.
    pub fn version(&self) -> u64 {
        self.shared.version.load(Ordering::SeqCst)
    }

    /// Android says the phone's network changed: the link looks for a new path to the
    /// computer, or tries again at once if it was waiting to.
    pub fn network_changed(&self) {
        self.shared.network.send_modify(|changes| *changes += 1);
    }

    /// The connection events since the last call, oldest first, for the app's log
    /// (fix-phone-scroll-link D1).
    pub fn take_link_log(&self) -> Vec<String> {
        self.shared.lock().link_log.drain(..).collect()
    }

    /// Pending notification actions since the last call, oldest first
    /// (add-phone-notifications D2). Never persisted or written to logs.
    pub fn take_alerts(&self) -> Vec<PhoneAlert> {
        self.shared.flush_due_alerts(Instant::now());
        self.shared.lock().alerts.drain(..).collect()
    }

    /// Whether this phone is currently the selected computer's last device used.
    pub fn is_last_device(&self) -> bool {
        self.shared.lock().last_device_here
    }

    /// Display name of the currently selected computer, if any.
    pub fn selected_computer_name(&self) -> Option<String> {
        self.shared
            .lock()
            .computers
            .selected()
            .map(|computer| computer.name.clone())
    }

    /// Updates which notification kinds should be evaluated (add-phone-notifications D4).
    pub fn set_notifications(&self, needs_you: bool, replied: bool) {
        let mut state = self.shared.lock();
        state.notify_settings = NotifySettings { needs_you, replied };
        if !replied {
            state.pending_replies.clear();
        }
    }

    /// Switches between foreground and background-watching mode (add-phone-notifications D3):
    /// background mode tells the host `visible = false` and caps reconnect backoff at 60 s.
    pub fn set_backgrounded(&self, backgrounded: bool) {
        {
            let mut state = self.shared.lock();
            state.backgrounded = backgrounded;
            if backgrounded {
                state.want_interact = false;
            }
        }
        self.set_home_visible(!backgrounded);
    }

    /// Tells the selected computer that the owner deliberately interacted with Headquarter on
    /// this phone (add-phone-notifications D1). Kept pending until confirmed or backgrounded so a
    /// stale socket that dies right after foregrounding still flushes `Interact` on reconnect.
    pub fn interact(&self) {
        let connected = {
            let mut state = self.shared.lock();
            state.want_interact = true;
            state.link == LinkStatus::Connected
        };
        if connected && let Ok(tx) = self.link_tx() {
            let _ = tx.send(Command::Tell(Request::Interact {}));
        }
    }

    /// Blocks until the version moves past `seen`, or for `timeout_ms`, and returns it. The
    /// app waits here on a background thread instead of reading `version` every frame.
    pub fn wait_change(&self, seen: u64, timeout_ms: u32) -> u64 {
        let deadline = Instant::now() + Duration::from_millis(timeout_ms.into());
        let (lock, moved) = &self.shared.moved;
        let mut guard = lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        loop {
            let now = self.shared.version.load(Ordering::SeqCst);
            let left = deadline.saturating_duration_since(Instant::now());
            if now != seen || left.is_zero() {
                return now;
            }
            guard = moved
                .wait_timeout(guard, left)
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .0;
        }
    }

    pub fn computers(&self) -> Vec<ComputerInfo> {
        let state = self.shared.lock();
        state
            .computers
            .list
            .iter()
            .map(|computer| ComputerInfo {
                id: computer.id.clone(),
                name: computer.name.clone(),
                relay: computer.relay.clone(),
                paired_at: computer.paired_at,
                last_seen_at: computer.last_seen_at,
                selected: state.computers.selected.as_deref() == Some(computer.id.as_str()),
            })
            .collect()
    }

    pub fn status(&self) -> LinkStatus {
        self.shared.lock().link.clone()
    }

    /// When home was last known to be current, while reconnecting.
    pub fn current_at(&self) -> Option<u64> {
        self.shared.lock().current_at
    }

    pub fn home(&self) -> Home {
        self.shared.lock().mirror.home(hq_signals::now_ms())
    }

    pub fn past_conversations(&self) -> Vec<PastConversation> {
        self.shared.lock().mirror.past(hq_signals::now_ms())
    }

    /// How the connection runs: "direct" or "relayed", with the round trip.
    pub fn path(&self) -> Option<String> {
        let connection = self.shared.lock().connection.clone()?;
        let paths = connection.paths();
        let selected = paths.iter().find(|path| path.is_selected())?;
        let kind = if selected.is_relay() {
            "relayed"
        } else {
            "direct"
        };
        Some(format!("{kind} · {} ms", selected.rtt().as_millis()))
    }

    /// Pairs with the computer showing `code`, names this phone `name`, selects the
    /// computer and connects to it (D3).
    pub fn pair(&self, code: String, name: String) -> Result<ComputerInfo, MobileError> {
        let code = PairingCode::parse(&code).map_err(|_| MobileError::Refused {
            reason: "This isn't a Headquarter pairing code.".into(),
        })?;
        let had_selected = self.shared.lock().computers.selected.is_some();
        self.disconnect();
        let (host, relay) = match self.runtime.block_on(pair_once(&self.key, &code, name)) {
            Ok(paired) => paired,
            Err(error) => {
                if had_selected {
                    self.connect();
                }
                return Err(error);
            }
        };
        let now = hq_signals::now_ms();
        let computer = Computer {
            id: code.host.to_string(),
            name: host,
            relay: relay.or_else(|| code.relay.as_ref().map(ToString::to_string)),
            addrs: code.addrs.iter().map(ToString::to_string).collect(),
            paired_at: now,
            last_seen_at: Some(now),
        };
        let snapshot = {
            let mut state = self.shared.lock();
            state.computers.upsert(computer.clone());
            state.mirror = mirror::Mirror::default();
            state.link = LinkStatus::Off;
            state.computers.clone()
        };
        snapshot.save(&self.shared.folder).map_err(failed)?;
        self.shared.changed();
        self.connect();
        Ok(ComputerInfo {
            id: computer.id,
            name: computer.name,
            relay: computer.relay,
            paired_at: computer.paired_at,
            last_seen_at: computer.last_seen_at,
            selected: true,
        })
    }

    /// Shows another computer: disconnects from the current one and connects to it.
    pub fn select(&self, id: String) -> Result<(), MobileError> {
        self.disconnect();
        let snapshot = {
            let mut state = self.shared.lock();
            if !state.computers.select(&id) {
                return Err(failed("this computer is not paired"));
            }
            state.mirror = mirror::Mirror::default();
            state.current_at = None;
            state.last_device_here = false;
            state.pending_replies.clear();
            state.notified_sessions.clear();
            state.computers.clone()
        };
        snapshot.save(&self.shared.folder).map_err(failed)?;
        self.shared.changed();
        self.connect();
        Ok(())
    }

    /// Connects to the selected computer, unless already connected to it (the app came
    /// to the screen).
    pub fn connect(&self) {
        let Some(id) = self.shared.lock().computers.selected.clone() else {
            let mut state = self.shared.lock();
            state.link = LinkStatus::NoComputer;
            drop(state);
            self.shared.changed();
            return;
        };
        let mut link = self
            .link
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let status = self.shared.lock().link.clone();
        // A link that gave up (versions differ, phone unknown) tries again when the app
        // returns: the owner may have updated the computer meanwhile.
        let gave_up = matches!(
            status,
            LinkStatus::ComputerTooOld { .. } | LinkStatus::AppTooOld { .. } | LinkStatus::NotKnown
        );
        if !gave_up && link.as_ref().is_some_and(|link| link.computer == id) {
            return;
        }
        let connected = status == LinkStatus::Connected;
        let link_id = {
            let mut state = self.shared.lock();
            state.link_id = state.link_id.wrapping_add(1);
            state.link_id
        };
        let started = Link::start(
            &self.runtime,
            Arc::clone(&self.shared),
            self.key.clone(),
            id,
            link_id,
        );
        if let Some(previous) = link.replace(started) {
            previous.stop(&self.runtime, connected);
        }
    }

    /// Disconnects (the app left the screen). Home keeps what it knew.
    pub fn disconnect(&self) {
        let link = self
            .link
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        let connected = {
            let mut state = self.shared.lock();
            let was_connected = state.link == LinkStatus::Connected;
            state.link_id = state.link_id.wrapping_add(1);
            state.connection = None;
            state.link = match state.computers.selected() {
                Some(_) => LinkStatus::Off,
                None => LinkStatus::NoComputer,
            };
            was_connected
        };
        if let Some(link) = link {
            link.stop(&self.runtime, connected);
        }
        self.shared.changed();
    }

    /// Unpairs a computer (D5): removes this phone there when it is connected, then
    /// forgets it here. Returns whether the computer removed the phone.
    pub fn unpair(&self, id: String) -> Result<bool, MobileError> {
        let (was_selected, connected) = {
            let state = self.shared.lock();
            let selected = state.computers.selected.as_deref() == Some(id.as_str());
            (selected, selected && state.link == LinkStatus::Connected)
        };
        let removed = connected && matches!(self.ask(Request::Unpair {}), Ok(Response::Unpaired));
        if was_selected {
            self.disconnect();
        }
        let (snapshot, reconnect) = {
            let mut state = self.shared.lock();
            state.computers.remove(&id);
            if was_selected {
                state.mirror = mirror::Mirror::default();
                state.current_at = None;
                state.link = match state.computers.selected() {
                    Some(_) => LinkStatus::Off,
                    None => LinkStatus::NoComputer,
                };
            }
            (
                state.computers.clone(),
                was_selected && state.computers.selected().is_some(),
            )
        };
        snapshot.save(&self.shared.folder).map_err(failed)?;
        self.shared.changed();
        if reconnect {
            self.connect();
        }
        Ok(removed)
    }

    /// Opens a running session at `cols` × `rows`. The phone becomes the device in use.
    pub fn open_session(&self, id: String, cols: u16, rows: u16) -> Result<(), MobileError> {
        self.open_terminal(Open {
            session: id,
            shell: false,
            cols: cols.max(1),
            rows: rows.max(1),
        })
    }

    /// Opens a running session's shell, starting it on the computer when none runs.
    pub fn open_shell(&self, id: String, cols: u16, rows: u16) -> Result<(), MobileError> {
        self.open_terminal(Open {
            session: id,
            shell: true,
            cols: cols.max(1),
            rows: rows.max(1),
        })
    }

    /// Starts an inactive session again on the computer, on its conversation. The app
    /// then opens it at its own grid.
    pub fn resume(&self, id: String) -> Result<(), MobileError> {
        self.ask(Request::Resume {
            session: id,
            term: Some("xterm-256color".into()),
            cwd: None,
        })
        .map(|_| ())
    }

    /// Puts a past conversation in the sidebar, on the phone and the desktop.
    pub fn add(&self, id: String) -> Result<(), MobileError> {
        self.ask(Request::Add { sessions: vec![id] }).map(|_| ())
    }

    pub fn close_terminal(&self) {
        self.shared.flush_drag_stats();
        let was_open = {
            let mut state = self.shared.lock();
            state.open_gen = state.open_gen.wrapping_add(1);
            state.terminal = None;
            state.ended = false;
            state.holder = None;
            state.open.take().is_some()
        };
        if was_open {
            let _ = self.ask(Request::Detach {});
        }
        self.shared.changed();
    }

    pub fn screen(&self) -> Option<Screen> {
        self.shared.lock().terminal.as_ref().map(Terminal::screen)
    }

    /// The open session's agent exited.
    pub fn terminal_ended(&self) -> bool {
        self.shared.lock().ended
    }

    /// Where the open session is in use when it is not this phone: the computer's name, or
    /// another phone's. The app then leaves the session for home (refine-in-use-elsewhere D4).
    pub fn in_use_elsewhere(&self) -> Option<String> {
        let state = self.shared.lock();
        match state.holder.as_ref()? {
            Holder::Here => None,
            Holder::Computer => Some(state.computers.selected().map_or_else(
                || "the computer".to_owned(),
                |computer| computer.name.clone(),
            )),
            Holder::Phone { name } => Some(name.clone()),
        }
    }

    /// The owner looks at the open terminal, or left it for another screen.
    pub fn set_watching(&self, watching: bool) {
        self.shared.lock().watching = watching;
    }

    /// A new grid for the open terminal, such as after a pinch.
    pub fn resize(&self, cols: u16, rows: u16) {
        let (cols, rows) = (cols.max(1), rows.max(1));
        let resized = {
            let mut state = self.shared.lock();
            let Some(terminal) = state.terminal.as_mut() else {
                return;
            };
            if terminal.size() == (cols, rows) {
                false
            } else {
                terminal.resize(cols, rows);
                if let Some(open) = state.open.as_mut() {
                    (open.cols, open.rows) = (cols, rows);
                }
                true
            }
        };
        if resized {
            self.tell(Command::Tell(Request::Resize { cols, rows }));
            self.shared.changed();
        }
    }

    /// Scrolls the open terminal by `lines` at the cell `row`, `col`. Positive goes back.
    /// A full-screen agent scrolls itself, so it is sent wheel reports or arrows; other
    /// output scrolls the phone's history (fix-phone-scroll D1).
    pub fn scroll(&self, lines: i32, row: u16, col: u16) {
        let Ok(tx) = self.link_tx() else {
            let mut state = self.shared.lock();
            if let Some(terminal) = state.terminal.as_mut()
                && terminal.drag(lines, row, col, Instant::now()) == Dragged::Local
            {
                drop(state);
                self.shared.changed();
            }
            return;
        };
        let (dragged, open_gen) = {
            let mut state = self.shared.lock();
            let open_gen = state.open_gen;
            let dragged = match state.terminal.as_mut() {
                Some(terminal) => terminal.drag(lines, row, col, Instant::now()),
                None => return,
            };
            (dragged, open_gen)
        };
        match dragged {
            Dragged::Local => self.shared.changed(),
            Dragged::Waiting => {}
            Dragged::Send(batch) => {
                send_scroll_batch(
                    self.runtime.handle(),
                    Arc::clone(&self.shared),
                    tx,
                    open_gen,
                    batch,
                );
            }
        }
    }

    /// Erases `erase` characters of the session's input with Backspace, then types `text`,
    /// new lines (`\n`, Ctrl+J) included and no Enter: the phone's keyboard edits the agent's
    /// own box as it types (refine-phone-typing-and-links D6).
    pub fn edit(&self, erase: u32, text: String) -> Result<(), MobileError> {
        let bytes = edit_bytes(erase, &text);
        if bytes.is_empty() {
            return Ok(());
        }
        self.follow_output();
        self.send_input(bytes)
    }

    /// Sends an image to the computer for the open session, on a stream of its own, then
    /// pastes the path the computer answers into the open terminal, as a drop of a file
    /// pastes it (add-image-upload D5, D6). Progress shows through `sending`. The image is
    /// held only in memory.
    pub fn send_image(&self, image: Vec<u8>) -> Result<(), MobileError> {
        let total = image.len() as u64;
        let (session, connection) = {
            let mut state = self.shared.lock();
            if state.sending.is_some() {
                return Err(failed("another image is already being sent"));
            }
            let open = state
                .open
                .as_ref()
                .filter(|open| !open.shell)
                .ok_or_else(|| failed("no session is open"))?;
            let session = open.session.clone();
            let connection = state.connection.clone().ok_or(MobileError::NotConnected)?;
            state.sending = Some(Sending { sent: 0, total });
            (session, connection)
        };
        self.shared.changed();
        struct SendingGuard(Arc<Shared>);
        impl Drop for SendingGuard {
            fn drop(&mut self) {
                self.0.set_sending(None);
            }
        }
        let _guard = SendingGuard(Arc::clone(&self.shared));
        let shared = Arc::clone(&self.shared);
        let saved = self
            .runtime
            .block_on(link::upload(&connection, &session, &image, |sent| {
                shared.set_sending(Some(Sending { sent, total }));
            }));
        drop(_guard);
        let path = saved?;
        let bracketed = {
            let state = self.shared.lock();
            let same_session = state
                .open
                .as_ref()
                .is_some_and(|open| open.session == session && !open.shell)
                && !state.ended;
            if !same_session {
                return Ok(());
            }
            state
                .terminal
                .as_ref()
                .is_some_and(Terminal::bracketed_paste)
        };
        let bytes = hq_protocol::paste::paste(&hq_protocol::paste::typed_paths(&[path]), bracketed);
        self.follow_output();
        self.send_input(bytes)
    }

    /// Moves the agent's cursor to a tapped cell on its own row with arrow presses
    /// (add-phone-cursor-movement D2). Returns whether the tap was on the cursor's row.
    pub fn move_cursor_to(&self, row: u16, col: u16) -> Result<bool, MobileError> {
        let (steps, left, right) = {
            let state = self.shared.lock();
            let Some(terminal) = state.terminal.as_ref() else {
                return Ok(false);
            };
            let Some(steps) = terminal.cursor_steps(row, col) else {
                return Ok(false);
            };
            (
                steps,
                terminal.key_bytes(Key::Left).to_vec(),
                terminal.key_bytes(Key::Right).to_vec(),
            )
        };
        if steps != 0 {
            let arrow = if steps < 0 { left } else { right };
            self.send_input(arrow.repeat(steps.unsigned_abs() as usize))?;
        }
        Ok(true)
    }

    /// How far the image being sent has got; none while nothing is sent.
    pub fn sending(&self) -> Option<Sending> {
        self.shared.lock().sending
    }

    /// The web address at a cell of the open terminal as drawn, if any (D4).
    pub fn link_at(&self, row: u16, col: u16) -> Option<String> {
        self.shared.lock().terminal.as_mut()?.link_at(row, col)
    }

    pub fn send_key(&self, key: Key) -> Result<(), MobileError> {
        let bytes = match self.shared.lock().terminal.as_ref() {
            Some(terminal) => terminal.key_bytes(key).to_vec(),
            None => return Err(failed("no terminal is open")),
        };
        self.follow_output();
        self.send_input(bytes)
    }

    /// The owner came back to the open terminal: it takes the phone's size again.
    pub fn focus(&self) {
        self.tell(Command::Tell(Request::Focus {}));
        self.interact();
    }

    /// Home is on screen or not: the host reads usage only while a client shows it.
    pub fn set_home_visible(&self, visible: bool) {
        if let Ok(tx) = self.link_tx() {
            let (answer, _ignored) = oneshot::channel();
            let _ = tx.send(Command::Ask {
                request: Request::Visible { visible },
                answer,
            });
        }
    }
}

impl Phone {
    /// Typing returns the view to the latest output.
    fn follow_output(&self) {
        let moved = self
            .shared
            .lock()
            .terminal
            .as_mut()
            .is_some_and(Terminal::scroll_to_bottom);
        if moved {
            self.shared.changed();
        }
    }

    /// Sends input in bounded chunks so large pastes never exceed `MAX_PAYLOAD`.
    fn send_input(&self, bytes: Vec<u8>) -> Result<(), MobileError> {
        let tx = self.link_tx()?;
        if bytes.len() <= INPUT_CHUNK {
            return tx
                .send(Command::Input(bytes))
                .map_err(|_| MobileError::NotConnected);
        }
        for chunk in bytes.chunks(INPUT_CHUNK) {
            tx.send(Command::Input(chunk.to_vec()))
                .map_err(|_| MobileError::NotConnected)?;
        }
        Ok(())
    }
}

/// Pairs over a connection of its own: `Pair`, then `Paired` and the welcome. Returns the
/// computer's name and relay.
async fn pair_once(
    key: &SecretKey,
    code: &PairingCode,
    name: String,
) -> Result<(String, Option<String>), MobileError> {
    let relays = link::relays_for(code.relay.as_ref().map(ToString::to_string).as_deref());
    let (endpoint, connection, mut send, mut recv) = link::dial(key, &relays, code.addr())
        .await
        .map_err(|reason| MobileError::Failed {
            reason: format!("Couldn't reach the computer: {reason}"),
        })?;
    let outcome = pair_exchange(&mut send, &mut recv, &code.secret, name).await;
    connection.close(0u32.into(), b"paired");
    endpoint.close().await;
    outcome
}

async fn pair_exchange(
    send: &mut iroh::endpoint::SendStream,
    recv: &mut iroh::endpoint::RecvStream,
    secret: &str,
    name: String,
) -> Result<(String, Option<String>), MobileError> {
    let pair = Request::Pair {
        secret: secret.to_owned(),
        name,
        kind: hq_protocol::DeviceKind::Phone,
    };
    tokio::time::timeout(
        ANSWER_WAIT,
        hq_remote::write_frame(send, &Frame::request(&pair)),
    )
    .await
    .map_err(|_| failed("the computer did not answer in time"))?
    .map_err(failed)?;
    let mut paired = false;
    loop {
        let frame = tokio::time::timeout(ANSWER_WAIT, hq_remote::read_frame(recv))
            .await
            .map_err(|_| failed("the computer did not answer in time"))?;
        let Ok(Some(Frame::Control(bytes))) = frame else {
            return Err(failed("the computer closed the connection"));
        };
        match Response::parse(&bytes).map_err(failed)? {
            Response::Paired { .. } => paired = true,
            Response::RemoteWelcome { host, relay, .. } if paired => return Ok((host, relay)),
            Response::Error { message, .. } => {
                return Err(MobileError::Refused { reason: message });
            }
            _ => continue,
        }
    }
}

/// Sends a scroll batch, then a request the computer answers in order behind the output it
/// has queued (`Usage`). Its answer records link timing stats (D4) and releases the next
/// waiting batch when `open_gen` still matches (fix-phone-scroll-latency D1).
fn send_scroll_batch(
    runtime: &tokio::runtime::Handle,
    shared: Arc<Shared>,
    tx: tokio::sync::mpsc::UnboundedSender<Command>,
    open_gen: u64,
    batch: OutgoingBatch,
) {
    if tx.send(Command::Input(batch.bytes)).is_err() {
        return;
    }
    let (answer, answered) = oneshot::channel();
    if tx
        .send(Command::Ask {
            request: Request::Usage {},
            answer,
        })
        .is_err()
    {
        return;
    }
    {
        let mut state = shared.lock();
        if state.open_gen == open_gen {
            let path = state.connection.as_ref().map_or("unknown", link::path_kind);
            state.drag_stats.record_sent(batch.depth, path);
            state.drag_timer_gen = state.drag_timer_gen.wrapping_add(1);
            let timer_gen = state.drag_timer_gen;
            if let Some(prev) = state.drag_timer.take() {
                prev.abort();
            }
            let shared_timer = Arc::clone(&shared);
            let handle = runtime.spawn(async move {
                tokio::time::sleep(SCROLL_LOG_IDLE).await;
                let mut state = shared_timer.lock();
                if state.drag_timer_gen != timer_gen {
                    return;
                }
                state.drag_timer = None;
                let line = state.drag_stats.format_line();
                state.drag_stats = DragStats::default();
                if let Some(line) = line {
                    if state.link_log.len() == LINK_LOG_KEPT {
                        state.link_log.pop_front();
                    }
                    state.link_log.push_back(line);
                }
            });
            state.drag_timer = Some(handle.abort_handle());
        }
    }
    let batch_id = batch.id;
    let next_runtime = runtime.clone();
    runtime.spawn(async move {
        // A lost link drops the answer at once; the batch's own timeout covers the rest.
        let got_answer = answered.await.is_ok();
        let next = {
            let mut state = shared.lock();
            if state.open_gen != open_gen {
                None
            } else {
                let (elapsed, next) = match state.terminal.as_mut() {
                    Some(terminal) => terminal.batch_answered(batch_id, Instant::now()),
                    None => (None, None),
                };
                if got_answer && let Some(rtt) = elapsed {
                    state.drag_stats.record_answer(rtt);
                }
                next
            }
        };
        if let Some(next) = next {
            send_scroll_batch(&next_runtime, shared, tx, open_gen, next);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_edit_erases_then_types_without_enter() {
        assert_eq!(edit_bytes(0, "fix it"), b"fix it");
        assert_eq!(edit_bytes(4, "the "), b"\x7f\x7f\x7f\x7fthe ");
        assert_eq!(edit_bytes(0, "first\nsecond"), b"first\nsecond");
        assert_eq!(edit_bytes(1, ""), b"\x7f");
        assert!(edit_bytes(0, "").is_empty());
    }

    #[test]
    fn waiting_returns_when_the_version_moves_or_times_out() {
        let folder = std::env::temp_dir().join(format!("hq-mobile-wait-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let phone = Phone::new(new_phone_key(), folder.to_string_lossy().into_owned()).unwrap();
        let seen = phone.version();

        let started = Instant::now();
        assert_eq!(phone.wait_change(seen, 50), seen);
        assert!(started.elapsed() >= Duration::from_millis(50));

        let shared = Arc::clone(&phone.shared);
        let mover = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(30));
            shared.changed();
        });
        let started = Instant::now();
        assert_eq!(phone.wait_change(seen, 5_000), seen + 1);
        assert!(started.elapsed() < Duration::from_secs(2));
        mover.join().unwrap();
        // Already moved: no wait at all.
        assert_eq!(phone.wait_change(seen, 5_000), seen + 1);
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn the_welcome_keeps_the_computer_current() {
        let folder = std::env::temp_dir().join(format!("hq-mobile-welcome-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let mut computers = Computers::default();
        computers.upsert(Computer {
            id: "host".into(),
            name: "Old name".into(),
            relay: Some("https://old.example.com./".into()),
            addrs: Vec::new(),
            paired_at: 1,
            last_seen_at: None,
        });
        let phone = Phone::new(new_phone_key(), folder.to_string_lossy().into_owned()).unwrap();
        phone.shared.lock().computers = computers;
        phone.shared.welcomed(
            0,
            "host",
            "MacBook".into(),
            Some("https://new.example.com./".into()),
        );
        // No relay in a welcome keeps the one known.
        phone.shared.welcomed(0, "host", "MacBook".into(), None);
        let saved = Computers::load(&folder).unwrap();
        let computer = saved.selected().unwrap();
        assert_eq!(computer.name, "MacBook");
        assert_eq!(computer.relay.as_deref(), Some("https://new.example.com./"));
        assert!(computer.last_seen_at.is_some());
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn stale_link_callbacks_are_ignored() {
        let folder = std::env::temp_dir().join(format!("hq-mobile-stale-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let phone = Phone::new(new_phone_key(), folder.to_string_lossy().into_owned()).unwrap();
        phone.shared.lock().link_id = 5;
        phone.shared.set_link(4, LinkStatus::Connecting);
        assert_eq!(phone.status(), LinkStatus::NoComputer);
        phone.shared.set_link(5, LinkStatus::Connecting);
        assert_eq!(phone.status(), LinkStatus::Connecting);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn the_open_terminal_says_where_it_is_in_use() {
        let folder = std::env::temp_dir().join(format!("hq-mobile-in-use-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let phone = Phone::new(new_phone_key(), folder.to_string_lossy().into_owned()).unwrap();
        let mut computers = Computers::default();
        computers.upsert(Computer {
            id: "host".into(),
            name: "MacBook".into(),
            relay: None,
            addrs: Vec::new(),
            paired_at: 1,
            last_seen_at: None,
        });
        phone.shared.lock().computers = computers;
        let in_use = |holder: Holder| Response::InUse { holder };

        // Nothing open: nothing to cover.
        assert!(matches!(
            phone.shared.take_in(0, "host", in_use(Holder::Computer)),
            Taken::Change
        ));
        assert_eq!(phone.in_use_elsewhere(), None);

        phone.shared.lock().open = Some(Open {
            session: "s".into(),
            shell: false,
            cols: 54,
            rows: 40,
        });
        assert_eq!(phone.in_use_elsewhere(), None, "before the host says");
        // A notice is never taken for the answer to a request.
        assert!(matches!(
            phone.shared.take_in(0, "host", in_use(Holder::Computer)),
            Taken::Change
        ));
        assert_eq!(phone.in_use_elsewhere().as_deref(), Some("MacBook"));
        phone.shared.take_in(
            0,
            "host",
            in_use(Holder::Phone {
                name: "Pixel 8".into(),
            }),
        );
        assert_eq!(phone.in_use_elsewhere().as_deref(), Some("Pixel 8"));
        phone.shared.take_in(0, "host", in_use(Holder::Here));
        assert_eq!(phone.in_use_elsewhere(), None);

        phone.shared.take_in(0, "host", in_use(Holder::Computer));
        phone.close_terminal();
        assert_eq!(phone.in_use_elsewhere(), None, "closing forgets it");
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn drag_stats_logs_timings_only_without_content() {
        let mut stats = DragStats::default();
        assert_eq!(stats.format_line(), None);
        stats.record_sent(1, "relayed");
        stats.record_sent(2, "relayed");
        stats.record_sent(3, "relayed");
        stats.record_answer(Duration::from_millis(120));
        stats.record_answer(Duration::from_millis(80));
        stats.record_answer(Duration::from_millis(95));
        assert_eq!(
            stats.format_line().as_deref(),
            Some("scroll batches=3 answer_ms median=95 max=120 deepest=3 path=relayed")
        );
    }

    fn test_session(id: &str, status: Status) -> SessionInfo {
        SessionInfo {
            id: id.into(),
            agent: hq_signals::event::Agent::Claude,
            cwd: "/home/me/secret-folder".into(),
            name: "Fix login".into(),
            agent_session_id: None,
            status,
            needs_reason: None,
            created_at: 0,
            last_activity_at: 0,
            ended_at: None,
            live: true,
            origin: hq_protocol::Origin::Hosted,
            title: Some("Sensitive session title".into()),
            external: None,
            in_sidebar: true,
            group: None,
            owner_named: true,
            starting: false,
            start_error: None,
            offered: true,
            phone: None,
            background: Default::default(),
            review: false,
            folder_exists: true,
        }
    }

    #[test]
    fn phone_alerts_follow_last_device_settle_clear_and_keep_titles_out_of_logs() {
        let folder = std::env::temp_dir().join(format!("hq-mobile-alerts-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let phone = Phone::new(new_phone_key(), folder.to_string_lossy().into_owned()).unwrap();
        let mut computers = Computers::default();
        computers.upsert(Computer {
            id: "host-a".into(),
            name: "MacBook".into(),
            relay: None,
            addrs: Vec::new(),
            paired_at: 1,
            last_seen_at: None,
        });
        phone.shared.lock().computers = computers;
        phone.set_notifications(true, true);

        // Initial listing never notifies retroactively.
        phone.shared.listed(
            0,
            "host-a",
            vec![test_session("s1", Status::Working)],
            Vec::new(),
        );
        assert!(phone.take_alerts().is_empty());

        // While another device is last used, transitions stay quiet.
        let mut asking = test_session("s1", Status::NeedsYou);
        asking.needs_reason = Some(hq_signals::event::NeedsReason::Permission);
        phone.shared.take_in(
            0,
            "host-a",
            Response::SessionChanged {
                session: asking.clone(),
            },
        );
        assert!(phone.take_alerts().is_empty());

        // Phone becomes last device -> NeedsYou fires immediately.
        phone
            .shared
            .take_in(0, "host-a", Response::LastDevice { here: true });
        assert!(phone.is_last_device());
        phone.shared.take_in(
            0,
            "host-a",
            Response::SessionChanged {
                session: test_session("s1", Status::Working),
            },
        );
        phone
            .shared
            .take_in(0, "host-a", Response::SessionChanged { session: asking });
        assert_eq!(
            phone.take_alerts(),
            vec![PhoneAlert::Notify {
                computer_id: "host-a".into(),
                computer_name: "MacBook".into(),
                session_id: "s1".into(),
                title: "Fix login".into(),
                body: "Claude needs your permission".into(),
            }]
        );

        // Session answered/working elsewhere -> emits Clear.
        phone.shared.take_in(
            0,
            "host-a",
            Response::SessionChanged {
                session: test_session("s1", Status::Working),
            },
        );
        assert_eq!(
            phone.take_alerts(),
            vec![PhoneAlert::Clear {
                computer_id: "host-a".into(),
                session_id: "s1".into(),
            }]
        );

        // DoneUnread settles after 10 s quiet.
        let start = Instant::now();
        phone.shared.take_in_at(
            0,
            "host-a",
            Response::SessionChanged {
                session: test_session("s1", Status::DoneUnread),
            },
            start,
        );
        phone
            .shared
            .flush_due_alerts(start + Duration::from_secs(9));
        assert!(phone.take_alerts().is_empty());
        phone
            .shared
            .flush_due_alerts(start + Duration::from_secs(10));
        assert_eq!(
            phone.take_alerts(),
            vec![PhoneAlert::Notify {
                computer_id: "host-a".into(),
                computer_name: "MacBook".into(),
                session_id: "s1".into(),
                title: "Fix login".into(),
                body: "Claude replied".into(),
            }]
        );

        // Watching in the foreground suppresses alerts for that open session.
        {
            let mut state = phone.shared.lock();
            state.open = Some(Open {
                session: "s1".into(),
                shell: false,
                cols: 54,
                rows: 40,
            });
            state.watching = true;
            state.backgrounded = false;
        }
        let mut ask2 = test_session("s1", Status::NeedsYou);
        ask2.needs_reason = Some(hq_signals::event::NeedsReason::Question);
        phone
            .shared
            .take_in(0, "host-a", Response::SessionChanged { session: ask2 });
        // Only the Clear from watching the previously notified session, no new Notify.
        assert_eq!(
            phone.take_alerts(),
            vec![PhoneAlert::Clear {
                computer_id: "host-a".into(),
                session_id: "s1".into(),
            }]
        );

        // Desktop takes over -> LastDevice(false) emits StandDown and keeps titles out of logs.
        phone
            .shared
            .take_in(0, "host-a", Response::LastDevice { here: false });
        assert!(!phone.is_last_device());
        assert_eq!(
            phone.take_alerts(),
            vec![PhoneAlert::StandDown {
                computer_id: "host-a".into(),
            }]
        );
        let logs = phone.take_link_log().join("\n");
        assert!(!logs.contains("Fix login"), "no session title in logs");
        assert!(!logs.contains("Sensitive"), "no agent title in logs");
        assert!(!logs.contains("secret-folder"), "no folder in logs");
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn interact_survives_stale_socket_and_never_steals_in_background() {
        let folder =
            std::env::temp_dir().join(format!("hq-mobile-stale-interact-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let phone = Phone::new(new_phone_key(), folder.to_string_lossy().into_owned()).unwrap();
        {
            let mut state = phone.shared.lock();
            state.link = LinkStatus::Connected;
        }
        // Calling interact() while a stale socket still looks Connected keeps want_interact true
        // so the immediate foreground reconnect still claims last-device.
        phone.interact();
        assert!(phone.shared.lock().want_interact);

        // Initial LastDevice(false) during reconnect setup (before LinkStatus::Connected) must not
        // clear want_interact before link setup flushes Request::Interact.
        phone.shared.lock().link = LinkStatus::Reconnecting {
            since_ms: 1,
            attempts: 1,
        };
        phone
            .shared
            .take_in(0, "host-a", Response::LastDevice { here: false });
        assert!(phone.shared.lock().want_interact);

        // Host confirmation clears want_interact.
        phone
            .shared
            .take_in(0, "host-a", Response::LastDevice { here: true });
        assert!(!phone.shared.lock().want_interact);

        // Backgrounding clears any unconfirmed interact so a later background reconnect never
        // steals last-device back from desktop.
        phone.interact();
        assert!(phone.shared.lock().want_interact);
        phone.set_backgrounded(true);
        assert!(!phone.shared.lock().want_interact);
        std::fs::remove_dir_all(folder).unwrap();
    }
}
