//! The host process: one per user, owning every hosted session, the session index,
//! and the control and hook sockets.

mod agent_check;
mod claude_usage;
mod close;
mod details;
mod folders;
mod history;
mod outside;
mod remote;
mod remove;
mod resources;
mod starting;
mod uploads;
mod usage;

use std::collections::{HashMap, HashSet};
use std::fs::OpenOptions;
use std::io::{BufRead, BufReader, Read};
use std::net::Shutdown;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use hq_config::SettingsWatcher;
use hq_discovery::{Platform, SearchContext};
use hq_protocol::{
    DeviceKind, ErrorCode, Frame, GroupInfo, Request, Response, SessionInfo, answer_hello,
    read_frame, write_frame,
};
use hq_signals::adapters::{self, Conversation, LaunchContext, OwnerSettings, hook};
use hq_signals::event::{Agent, EventKind, Source};
use hq_signals::external;
use hq_signals::forward::ForwardedPayload;
use hq_signals::helpers::{SESSION_ENV, is_terminal_report};
use hq_signals::history::{HistoryReader, HistoryRoots};
use hq_signals::now_ms;
use hq_signals::scanner::{PROGRAM_STATUS_SUPPORT_REPLY, Scanner, TerminalSignal};
use hq_signals::status::{SessionTracker, Status, Thresholds};
use hq_store::{Origin, SessionRow, Store, StoreError};
use portable_pty::{Child, CommandBuilder, PtySize, native_pty_system};

use crate::log::Log;
use crate::paths::HostPaths;
use crate::session::{Hosted, HostedParts, Outgoing, Report, Viewer};
use crate::snapshot::{HISTORY, PHONE_HISTORY};
use uploads::What;

const TICK: Duration = Duration::from_millis(250);
/// Output activity is fed to the status machine at most this often.
const OUTPUT_ACTIVITY_MS: u64 = 200;
/// How long `stop` waits for agents to exit after SIGHUP before leaving.
const STOP_GRACE: Duration = Duration::from_secs(3);
/// How long a new host waits for a stopping one to exit: its agents get `STOP_GRACE`,
/// and ending many of them takes longer.
const STOPPING_HOST_WAIT: Duration = Duration::from_secs(10);
/// Shortest id prefix accepted as a session reference.
const MIN_ID_PREFIX: usize = 4;
/// How long one answer of `claude agents --json` serves resumes (fix-claude-conversations D3).
const CLAUDE_RUNNING_REUSE: Duration = Duration::from_secs(3);
/// How long a stopped background conversation may take to leave Claude Code's list.
const BACKGROUND_STOP_WAIT: Duration = Duration::from_secs(8);
/// Tells programs that check it (Node's `supports-hyperlinks`, which Claude Code uses)
/// that the terminal opens links they mark up (OSC 8), so a link an agent wraps over
/// several lines still opens whole (add-terminal-links).
const LINKS_ENV: (&str, &str) = ("FORCE_HYPERLINK", "1");

pub struct HostOptions {
    pub paths: HostPaths,
    /// Executable providing `hook-forward` and `hook-statusline` (the `hq` binary).
    pub helper_exe: PathBuf,
    /// Exit after this long with no live sessions and no connected clients.
    pub idle_exit: Duration,
    /// How often Codex usage is read while a client shows usage.
    pub usage_interval: Duration,
    /// How often the agents' history is read again.
    pub history_interval: Duration,
    /// Where removed Claude transcripts go instead of the system Trash (tests only).
    pub trash_dir: Option<PathBuf>,
    /// How often the agents are looked at for a new version; the first look waits two
    /// of these (add-agent-update-check D1).
    pub agent_check_interval: Duration,
}

#[derive(Debug)]
pub enum HostError {
    AlreadyRunning,
    Io(&'static str, std::io::Error),
    Store(StoreError),
}

impl std::fmt::Display for HostError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            HostError::AlreadyRunning => f.write_str("the Headquarter host is already running"),
            HostError::Io(what, error) => write!(f, "{what}: {error}"),
            HostError::Store(error) => write!(f, "session index: {error}"),
        }
    }
}

impl std::error::Error for HostError {}

/// Runs the host until it is stopped or idle; the process exits from inside.
pub fn run(options: HostOptions) -> Result<(), HostError> {
    let paths = options.paths;
    std::fs::create_dir_all(&paths.dir).map_err(|error| HostError::Io("data folder", error))?;
    std::fs::set_permissions(&paths.dir, std::fs::Permissions::from_mode(0o700))
        .map_err(|error| HostError::Io("data folder permissions", error))?;

    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&paths.lock)
        .map_err(|error| HostError::Io("lock file", error))?;
    take_lock(&lock, &paths.control_socket)?;
    // The lock names its holder, so `hq stop` can tell a host that stopped from one a
    // service started again at once (split-host-and-app-install D4).
    {
        use std::io::Write;
        let mut named = &lock;
        let _ = lock
            .set_len(0)
            .and_then(|()| write!(named, "{}", std::process::id()));
    }

    // Leave the launching terminal's session so closing that terminal cannot end us.
    let _ = rustix::process::setsid();

    // Only the lock holder may remove sockets, so a stale file from a crash is safe
    // to delete here.
    let control = bind_private(&paths.control_socket)?;
    let hooks = bind_private(&paths.hook_socket)?;

    let store = Store::open(&paths.database).map_err(HostError::Store)?;
    let recovered = store
        .recover_interrupted(now_ms())
        .map_err(HostError::Store)?;

    let host = Arc::new(Host {
        log: Arc::new(Log::open(paths.log.clone())),
        paths,
        helper_exe: options.helper_exe,
        idle_exit: options.idle_exit,
        usage_interval: options.usage_interval,
        history_interval: options.history_interval,
        trash_dir: options.trash_dir,
        agent_check_interval: options.agent_check_interval,
        checks: Mutex::new(agent_check::CheckBook::default()),
        store: Mutex::new(store),
        live: Mutex::new(HashMap::new()),
        resuming: Mutex::new(HashSet::new()),
        shells: Mutex::new(HashMap::new()),
        starting_shells: Mutex::new(HashSet::new()),
        shells_changed: Condvar::new(),
        starts: starting::Starts::default(),
        subscribers: Mutex::new(Vec::new()),
        last_device: Mutex::new(DeviceIdentity::Local),
        usage: Mutex::new(usage::UsageBook::default()),
        resources: Mutex::new(hq_signals::resources::Sampler::new()),
        usage_settled: Condvar::new(),
        details: Mutex::new(details::DetailsBook::default()),
        clients: AtomicUsize::new(0),
        next_viewer: AtomicU64::new(1),
        stopping: AtomicBool::new(false),
        history: Mutex::new(HistoryReader::new(HistoryRoots::standard())),
        titles: Mutex::new(HashMap::new()),
        offered: Mutex::new(HashSet::new()),
        agy_conversations: Mutex::new(Vec::new()),
        claude_running: Mutex::new(None),
        outside: Mutex::new(outside::OutsideView::default()),
        outside_wake: outside::OutsideWake::default(),
        first_import: history::FirstImport::default(),
        settings: Mutex::new(SettingsWatcher::new(
            hq_config::settings_path(),
            hq_discovery::KNOWN_AGENTS
                .iter()
                .map(|agent| agent.id)
                .collect(),
        )),
        remote: remote::Remote::default(),
        platform: hq_discovery::platform::detect(),
        login_path: Mutex::new(None),
        login_path_settled: (Mutex::new(false), Condvar::new()),
        folder_cache: Mutex::new(HashMap::new()),
        codex_rollout_cache: Mutex::new(external::RolloutMetaCache::default()),
        codex_rebind_inflight: Mutex::new(HashSet::new()),
        _lock: lock,
    });
    host.log.line(&format!(
        "host started pid={} marked_inactive={recovered}",
        std::process::id()
    ));

    host.spawn_signal_handler();
    {
        let host = Arc::clone(&host);
        thread::spawn(move || host.serve_hooks(hooks));
    }
    {
        let host = Arc::clone(&host);
        thread::spawn(move || host.tick_loop());
    }
    {
        let host = Arc::clone(&host);
        thread::spawn(move || host.capture_login_path());
    }
    {
        let host = Arc::clone(&host);
        thread::spawn(move || host.history_loop());
    }
    {
        let host = Arc::clone(&host);
        thread::spawn(move || host.outside_loop());
    }
    {
        let host = Arc::clone(&host);
        thread::spawn(move || host.details_loop());
    }
    host.load_usage();
    {
        let host = Arc::clone(&host);
        thread::spawn(move || host.usage_loop());
    }
    {
        let host = Arc::clone(&host);
        thread::spawn(move || host.follow_phones());
    }
    {
        let host = Arc::clone(&host);
        thread::spawn(move || host.agent_check_loop());
    }
    // Before any client: uploads past keeping never reach one (add-image-upload D4).
    host.sweep_uploads();
    {
        let host = Arc::clone(&host);
        thread::spawn(move || host.uploads_loop());
    }
    {
        let order = host.queue_starts();
        let host = Arc::clone(&host);
        thread::spawn(move || host.start_with_host(&order));
    }
    for stream in control.incoming() {
        let Ok(stream) = stream else { continue };
        let host = Arc::clone(&host);
        thread::spawn(move || host.serve(stream));
    }
    Ok(())
}

/// Takes the single-instance lock. A running host keeps its control socket; one that is
/// stopping removes it first and holds the lock until its agents have ended, so a host
/// started meanwhile (an update's restart, `hq` right after `hq stop`) waits for it
/// instead of giving up (fix-host-start-after-stop).
fn take_lock(lock: &std::fs::File, control_socket: &Path) -> Result<(), HostError> {
    let deadline = Instant::now() + STOPPING_HOST_WAIT;
    loop {
        match lock.try_lock() {
            Ok(()) => return Ok(()),
            Err(std::fs::TryLockError::WouldBlock) => {
                if control_socket.exists() || Instant::now() >= deadline {
                    return Err(HostError::AlreadyRunning);
                }
                thread::sleep(Duration::from_millis(50));
            }
            Err(std::fs::TryLockError::Error(error)) => {
                return Err(HostError::Io("lock file", error));
            }
        }
    }
}

fn bind_private(path: &Path) -> Result<UnixListener, HostError> {
    let _ = std::fs::remove_file(path);
    let listener = UnixListener::bind(path).map_err(|error| HostError::Io("socket", error))?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
        .map_err(|error| HostError::Io("socket permissions", error))?;
    Ok(listener)
}

/// Whether the agent has saved conversation `id`, so it can resume it. Only Claude Code
/// is checked: Headquarter gives it the id before anything is saved. Others count as
/// saved, and an unknown home folder too, so their resume works as before.
fn conversation_saved(agent: Agent, id: Option<&str>) -> bool {
    let (Agent::Claude, Some(id)) = (agent, id) else {
        return true;
    };
    let Some(projects) = claude_projects() else {
        return true;
    };
    hq_signals::history::claude_transcript(&projects, id).is_some()
}

/// Claude Code's saved conversations, one folder per project.
fn claude_projects() -> Option<PathBuf> {
    hq_signals::paths::claude_config_dir().map(|dir| dir.join("projects"))
}

/// Errors are boxed responses: `Response` is large and most calls succeed.
type OpResult<T> = Result<T, Box<Response>>;

fn fail(code: ErrorCode, message: impl Into<String>) -> Box<Response> {
    Box::new(Response::error(code, message))
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn bad_request(message: String) -> Box<Response> {
    fail(ErrorCode::BadRequest, message)
}

fn storage_error(error: StoreError) -> Box<Response> {
    fail(ErrorCode::Storage, error.to_string())
}

struct Host {
    paths: HostPaths,
    helper_exe: PathBuf,
    idle_exit: Duration,
    usage_interval: Duration,
    history_interval: Duration,
    trash_dir: Option<PathBuf>,
    agent_check_interval: Duration,
    /// Agents' executables as last seen, and their recorded checks.
    checks: Mutex<agent_check::CheckBook>,
    store: Mutex<Store>,
    live: Mutex<HashMap<String, Arc<Hosted>>>,
    /// Session ids currently being resumed, preventing concurrent duplicate spawns.
    resuming: Mutex<HashSet<String>>,
    /// Each session's shell, by session id; in memory only (add-session-shell-panel).
    shells: Mutex<HashMap<String, Arc<Hosted>>>,
    /// Session ids currently spawning a shell, preventing duplicate shells.
    starting_shells: Mutex<HashSet<String>>,
    shells_changed: Condvar,
    /// Sessions starting with the host, and why any could not (add-inactive-sessions).
    starts: starting::Starts,
    subscribers: Mutex<Vec<Subscriber>>,
    /// The client that last deliberately interacted with this host (add-phone-notifications D1).
    /// Lock order: `last_device` before `subscribers`.
    last_device: Mutex<DeviceIdentity>,
    usage: Mutex<usage::UsageBook>,
    /// The process table between Usage window samples (add-usage-window D1).
    resources: Mutex<hq_signals::resources::Sampler>,
    /// Signalled when a usage read finishes and its result has gone out.
    usage_settled: Condvar,
    /// Sessions' details, in memory only.
    details: Mutex<details::DetailsBook>,
    clients: AtomicUsize,
    next_viewer: AtomicU64,
    stopping: AtomicBool,
    log: Arc<Log>,
    history: Mutex<HistoryReader>,
    /// Agent titles by (agent, conversation id), for display only; never stored.
    titles: Mutex<HashMap<(Agent, String), String>>,
    /// The past conversations Add sessions offers, as the last history pass found them:
    /// still kept by their agent, and started by the owner (offer-continuable-sessions).
    offered: Mutex<HashSet<(Agent, String)>>,
    /// agy's top-level conversations as the last history pass read them, for linking
    /// agy processes in other terminals.
    agy_conversations: Mutex<Vec<outside::AgyConversation>>,
    /// Claude Code's running conversations, and when they were asked (`claude_running`).
    claude_running: Mutex<Option<(Instant, Vec<external::ExternalSession>)>>,
    outside: Mutex<outside::OutsideView>,
    outside_wake: outside::OutsideWake,
    first_import: history::FirstImport,
    settings: Mutex<SettingsWatcher>,
    /// Remote control's gateway, while it runs (add-remote-gateway).
    remote: remote::Remote,
    platform: Platform,
    /// The owner's login-shell `PATH`, captured once in the background at startup.
    login_path: Mutex<Option<String>>,
    /// Set once the login-shell `PATH` is known, unavailable, or turned off; agents
    /// started earlier may not find what they need (`hq_discovery::shell::agent_path`).
    login_path_settled: (Mutex<bool>, Condvar),
    /// Cached `Path::is_dir()` per unique session folder so hot `broadcast()` and startup
    /// `queue_starts()` never block on synchronous filesystem probes.
    folder_cache: Mutex<HashMap<String, bool>>,
    /// Metadata-only cache of Codex rollout headers (line 1 only) for background rebind.
    codex_rollout_cache: Mutex<external::RolloutMetaCache>,
    /// Live Codex session ids with an in-flight rollout rebind thread.
    codex_rebind_inflight: Mutex<HashSet<String>>,
    /// Held for the host's lifetime: the single-instance lock.
    _lock: std::fs::File,
}

/// Who a client connection belongs to for last-device-used tracking
/// (add-phone-notifications D1).
#[derive(Debug, Clone, PartialEq, Eq)]
enum DeviceIdentity {
    Local,
    Remote { id: String, kind: DeviceKind },
}

impl DeviceIdentity {
    /// The most scrollback lines this client is sent when it attaches.
    fn history(&self) -> usize {
        match self {
            DeviceIdentity::Remote {
                kind: DeviceKind::Phone,
                ..
            } => PHONE_HISTORY,
            _ => HISTORY,
        }
    }
}

/// A client receiving changes; `usage` also gets usage readings.
struct Subscriber {
    /// The connection subscribed; its subscriptions end with it.
    connection: u64,
    tx: mpsc::Sender<Outgoing>,
    usage: bool,
    /// The session whose details this client shows.
    follows: Option<String>,
    /// Whether the client's window can be seen; true until it says otherwise.
    visible: bool,
    /// The paired device behind the connection, as the remote gateway named it.
    device: Option<String>,
    /// Unique client identity for `Response::LastDevice`.
    identity: DeviceIdentity,
}

struct ClientGuard<'a>(&'a AtomicUsize);

impl<'a> ClientGuard<'a> {
    fn new(clients: &'a AtomicUsize) -> Self {
        clients.fetch_add(1, Ordering::SeqCst);
        ClientGuard(clients)
    }
}

impl Drop for ClientGuard<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

struct Reservation<'a> {
    set: &'a Mutex<HashSet<String>>,
    id: String,
    wake: Option<&'a Condvar>,
}

impl<'a> Reservation<'a> {
    fn new(set: &'a Mutex<HashSet<String>>, id: String, wake: Option<&'a Condvar>) -> Self {
        Reservation { set, id, wake }
    }
}

impl Drop for Reservation<'_> {
    fn drop(&mut self) {
        lock(self.set).remove(&self.id);
        if let Some(wake) = self.wake {
            wake.notify_all();
        }
    }
}

struct Spawned {
    hosted: Arc<Hosted>,
    reader: Box<dyn Read + Send>,
    child: Box<dyn Child + Send + Sync>,
}

impl Spawned {
    fn reap(self) {
        self.hosted.kill();
        drop(self.hosted);
        drop(self.reader);
        reap_child(self.child);
    }
}

pub(super) fn hangup_group(pid: u32) {
    let signaled = i32::try_from(pid)
        .ok()
        .and_then(rustix::process::Pid::from_raw)
        .is_some_and(|pgid| {
            rustix::process::kill_process_group(pgid, rustix::process::Signal::HUP).is_ok()
        });
    if !signaled {
        let _ = external::hangup(pid);
    }
}

pub(super) fn force_kill_group(pid: u32) {
    let signaled = i32::try_from(pid)
        .ok()
        .and_then(rustix::process::Pid::from_raw)
        .is_some_and(|pgid| {
            rustix::process::kill_process_group(pgid, rustix::process::Signal::KILL).is_ok()
        });
    if !signaled {
        let _ = external::force_kill(pid);
    }
}

fn reap_child(mut child: Box<dyn Child + Send + Sync>) {
    // Signal the PTY process group with SIGHUP without portable-pty's 200 ms SIGKILL so
    // wrapper scripts and their children both observe the 2 s grace period.
    if let Some(pid) = child.process_id() {
        hangup_group(pid);
    } else {
        let _ = child.clone_killer().kill();
    }
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline {
        if matches!(child.try_wait(), Ok(Some(_))) {
            return;
        }
        thread::sleep(Duration::from_millis(25));
    }
    if let Some(pid) = child.process_id() {
        force_kill_group(pid);
    }
    let _ = child.wait();
}

struct SpawnPlan<'a> {
    id: &'a str,
    agent: Agent,
    folder: &'a str,
    program: PathBuf,
    conversation: Conversation<'a>,
    extra_args: Vec<String>,
    term: Option<String>,
}

impl Host {
    // ---- connections -----------------------------------------------------------

    fn serve(self: Arc<Self>, stream: UnixStream) {
        let _client = ClientGuard::new(&self.clients);
        let Ok(mut write_half) = stream.try_clone() else {
            return;
        };
        let (tx, rx) = mpsc::channel::<Outgoing>();
        let connection = self.next_viewer.fetch_add(1, Ordering::SeqCst);
        let writer = thread::spawn(move || {
            for item in rx {
                match item {
                    Outgoing::Frame(frame) => {
                        if write_frame(&mut write_half, &frame).is_err() {
                            break;
                        }
                    }
                    Outgoing::Close => break,
                }
            }
            let _ = write_half.shutdown(Shutdown::Both);
        });
        let send = |response: Response| {
            let _ = tx.send(Outgoing::Frame(Frame::response(&response)));
        };

        let mut reader = BufReader::new(stream);
        let greeted = match read_frame(&mut reader) {
            Ok(Some(Frame::Control(bytes))) => match Request::parse(&bytes) {
                Ok(Request::Hello { protocol }) => {
                    let answer = answer_hello(protocol);
                    let welcomed = matches!(answer, Response::Welcome { .. });
                    send(answer);
                    welcomed
                }
                _ => {
                    send(Response::error(
                        ErrorCode::BadRequest,
                        "expected hello first",
                    ));
                    false
                }
            },
            _ => false,
        };

        let mut attached: Option<(Arc<Hosted>, u64)> = None;
        // An image arriving on this connection, which then attaches to nothing
        // (add-image-upload D1). Dropped unfinished, its partial file goes.
        let mut upload: Option<uploads::Upload> = None;
        // The paired device behind this connection, when the remote gateway names one.
        let mut device: Option<String> = None;
        let mut subscribed_usage = false;
        let mut identity = DeviceIdentity::Local;
        let mut stop_requested = false;
        loop {
            if !greeted {
                break;
            }
            let frame = match read_frame(&mut reader) {
                Ok(Some(frame)) => frame,
                Ok(None) => break,
                Err(error) => {
                    send(Response::error(ErrorCode::BadRequest, error.to_string()));
                    break;
                }
            };
            match frame {
                Frame::Input(bytes) => {
                    if let Some(mut current) = upload.take() {
                        match current.write(&bytes) {
                            Ok(uploads::Progress::More) => upload = Some(current),
                            Ok(uploads::Progress::Whole) => send(self.finish_upload(current)),
                            Err(refusal) => send(*self.refused_upload(&current, &refusal)),
                        }
                    } else if let Some((hosted, viewer)) = &attached {
                        if !is_terminal_report(&bytes) {
                            self.mark_interacted(&identity);
                        }
                        self.tracking_phone(hosted, || {
                            hosted.input_from(*viewer, &bytes, now_ms());
                        });
                        self.refresh(hosted);
                    }
                }
                Frame::Output(_) => {
                    send(Response::error(
                        ErrorCode::BadRequest,
                        "clients cannot send output frames",
                    ));
                    break;
                }
                Frame::Control(bytes) => {
                    let request = match Request::parse(&bytes) {
                        Ok(request) => request,
                        Err(error) => {
                            send(Response::error(ErrorCode::BadRequest, error));
                            break;
                        }
                    };
                    if let Some(current) = upload.take() {
                        send(self.cut_short(current));
                    }
                    match request {
                        Request::Hello { .. } => {
                            send(Response::error(ErrorCode::BadRequest, "already greeted"));
                        }
                        Request::List {} => {
                            self.wake_outside();
                            // Right after the host starts, the list would miss the
                            // owner's past conversations; wait for the first import.
                            self.wait_for_first_import(history::FIRST_IMPORT_WAIT);
                            match self.list_frames(device.as_deref()) {
                                Ok(frames) => {
                                    for frame in frames {
                                        send(frame);
                                    }
                                }
                                Err(error) => send(*error),
                            }
                        }
                        Request::New {
                            agent,
                            cwd,
                            args,
                            term,
                            name,
                            group,
                        } => {
                            self.mark_interacted(&identity);
                            send(
                                self.create(agent, &cwd, args, term, name, group)
                                    .map(|session| Response::Created { session })
                                    .unwrap_or_else(|error| *error),
                            );
                        }
                        Request::Upload { session, size } => {
                            self.mark_interacted(&identity);
                            match self.start_upload(&session, What::Image, size, attached.is_some())
                            {
                                Ok(started) => {
                                    upload = Some(started);
                                    send(Response::UploadReady {});
                                }
                                Err(error) => send(*error),
                            }
                        }
                        Request::UploadFile {
                            session,
                            name,
                            size,
                        } => {
                            self.mark_interacted(&identity);
                            let file = What::file(&name);
                            match self.start_upload(&session, file, size, attached.is_some()) {
                                Ok(started) => {
                                    send(Response::UploadReady {});
                                    // An empty file has no bytes to wait for.
                                    if size == 0 {
                                        send(self.finish_upload(started));
                                    } else {
                                        upload = Some(started);
                                    }
                                }
                                Err(error) => send(*error),
                            }
                        }
                        Request::Attach {
                            session,
                            cols,
                            rows,
                        } => {
                            self.mark_interacted(&identity);
                            if let Some((hosted, viewer)) = attached.take() {
                                self.tracking_phone(&hosted, || hosted.detach(viewer));
                            }
                            match self.live_session(&session) {
                                Ok(hosted) => {
                                    let viewer = self.next_viewer.fetch_add(1, Ordering::SeqCst);
                                    match self.info(&hosted.id) {
                                        Ok(session) => send(Response::Attached { session }),
                                        Err(error) => {
                                            send(*error);
                                            continue;
                                        }
                                    }
                                    self.tracking_phone(&hosted, || {
                                        hosted.attach(Viewer {
                                            id: viewer,
                                            tx: tx.clone(),
                                            cols,
                                            rows,
                                            device: device.clone(),
                                            history: identity.history(),
                                        });
                                    });
                                    self.refresh(&hosted);
                                    attached = Some((hosted, viewer));
                                }
                                Err(error) => send(*error),
                            }
                        }
                        Request::AttachShell {
                            session,
                            cols,
                            rows,
                        } => {
                            self.mark_interacted(&identity);
                            if let Some((hosted, viewer)) = attached.take() {
                                self.tracking_phone(&hosted, || hosted.detach(viewer));
                            }
                            match self.shell_for(&session) {
                                Ok((shell, row_id)) => {
                                    match self.info(&row_id) {
                                        Ok(session) => send(Response::Attached { session }),
                                        Err(error) => {
                                            send(*error);
                                            continue;
                                        }
                                    }
                                    let viewer = self.next_viewer.fetch_add(1, Ordering::SeqCst);
                                    shell.attach(Viewer {
                                        id: viewer,
                                        tx: tx.clone(),
                                        cols,
                                        rows,
                                        device: device.clone(),
                                        history: identity.history(),
                                    });
                                    attached = Some((shell, viewer));
                                }
                                Err(error) => send(*error),
                            }
                        }
                        Request::CloseShell { session } => {
                            self.mark_interacted(&identity);
                            send(
                                self.resolve(&session)
                                    .map(|row| {
                                        self.end_shell(&row.id);
                                        Response::Done
                                    })
                                    .unwrap_or_else(|error| *error),
                            );
                        }
                        Request::Resize { cols, rows } => {
                            if let Some((hosted, viewer)) = &attached {
                                hosted.resize(*viewer, cols, rows);
                            }
                        }
                        Request::Detach {} => {
                            if let Some((hosted, viewer)) = attached.take() {
                                self.tracking_phone(&hosted, || hosted.detach(viewer));
                            }
                            send(Response::Detached);
                        }
                        Request::Rename { session, name } => {
                            self.mark_interacted(&identity);
                            send(
                                self.rename(&session, &name)
                                    .map(|()| Response::Done)
                                    .unwrap_or_else(|error| *error),
                            );
                        }
                        Request::Close { session } => {
                            self.mark_interacted(&identity);
                            send(
                                self.close(&session)
                                    .map(|()| Response::Done)
                                    .unwrap_or_else(|error| *error),
                            );
                        }
                        Request::Kill { session } => {
                            self.mark_interacted(&identity);
                            send(
                                self.kill(&session)
                                    .map(|()| Response::Done)
                                    .unwrap_or_else(|error| *error),
                            );
                        }
                        Request::Resume { session, term, cwd } => {
                            self.mark_interacted(&identity);
                            send(
                                self.resume(&session, term, cwd.as_deref())
                                    .map(|session| Response::Created { session })
                                    .unwrap_or_else(|error| *error),
                            );
                        }
                        Request::BringIn { session, term } => {
                            self.mark_interacted(&identity);
                            send(
                                self.bring_in(&session, term)
                                    .map(|session| Response::Created { session })
                                    .unwrap_or_else(|error| *error),
                            );
                        }
                        Request::Add { sessions } => {
                            self.mark_interacted(&identity);
                            send(
                                self.add_to_sidebar(&sessions)
                                    .map(|()| Response::Done)
                                    .unwrap_or_else(|error| *error),
                            );
                        }
                        Request::Remove { sessions } => {
                            self.mark_interacted(&identity);
                            send(
                                self.remove_from_sidebar(&sessions)
                                    .map(|()| Response::Done)
                                    .unwrap_or_else(|error| *error),
                            );
                        }
                        Request::RemoveConversation { session, way } => {
                            self.mark_interacted(&identity);
                            send(
                                self.remove_conversation(&session, way)
                                    .map(|()| Response::Done)
                                    .unwrap_or_else(|error| *error),
                            );
                        }
                        Request::NewGroup { name, session } => {
                            self.mark_interacted(&identity);
                            send(
                                self.new_group(name.as_deref(), session.as_deref())
                                    .map(|group| Response::GroupCreated { group })
                                    .unwrap_or_else(|error| *error),
                            );
                        }
                        Request::RenameGroup { group, name } => {
                            self.mark_interacted(&identity);
                            send(
                                self.rename_group(group, &name)
                                    .map(|()| Response::Done)
                                    .unwrap_or_else(|error| *error),
                            );
                        }
                        Request::DeleteGroup { group } => {
                            self.mark_interacted(&identity);
                            send(
                                self.delete_group(group)
                                    .map(|()| Response::Done)
                                    .unwrap_or_else(|error| *error),
                            );
                        }
                        Request::MoveGroup { group, before } => {
                            self.mark_interacted(&identity);
                            send(
                                self.move_group(group, before)
                                    .map(|()| Response::Done)
                                    .unwrap_or_else(|error| *error),
                            );
                        }
                        Request::CollapseGroup { group, collapsed } => {
                            self.mark_interacted(&identity);
                            send(
                                self.collapse_group(group, collapsed)
                                    .map(|()| Response::Done)
                                    .unwrap_or_else(|error| *error),
                            );
                        }
                        Request::SetGroupColor { group, color } => {
                            self.mark_interacted(&identity);
                            send(
                                self.set_group_color(group, color.as_deref())
                                    .map(|()| Response::Done)
                                    .unwrap_or_else(|error| *error),
                            );
                        }
                        Request::SetGroup { session, group } => {
                            self.mark_interacted(&identity);
                            send(
                                self.set_group(&session, group)
                                    .map(|()| Response::Done)
                                    .unwrap_or_else(|error| *error),
                            );
                        }
                        Request::Seen { session } => {
                            self.mark_interacted(&identity);
                            send(
                                self.seen(&session)
                                    .map(|()| Response::Done)
                                    .unwrap_or_else(|error| *error),
                            );
                        }
                        Request::Subscribe { usage } => {
                            if usage {
                                subscribed_usage = true;
                            }
                            {
                                let last = lock(&self.last_device);
                                let here = *last == identity;
                                let mut subscribers = lock(&self.subscribers);
                                subscribers.push(Subscriber {
                                    connection,
                                    tx: tx.clone(),
                                    usage,
                                    follows: None,
                                    visible: true,
                                    device: device.clone(),
                                    identity: identity.clone(),
                                });
                                // Queue `Done` and initial `LastDevice` before releasing
                                // `last_device` and `subscribers`, so every broadcast comes
                                // after the answer.
                                send(Response::Done);
                                send(Response::LastDevice { here });
                            }
                            self.wake_outside();
                        }
                        Request::Visible { visible } => {
                            for subscriber in lock(&self.subscribers).iter_mut() {
                                if subscriber.connection == connection {
                                    subscriber.visible = visible;
                                }
                            }
                            if visible {
                                self.wake_outside();
                            }
                            send(Response::Done);
                        }
                        Request::FollowDetails { session } => {
                            self.follow_details(connection, session);
                            send(Response::Done);
                        }
                        Request::Usage {} => send(Response::Usage {
                            agents: self.usage(subscribed_usage),
                        }),
                        Request::RefreshUsage {} => {
                            self.mark_interacted(&identity);
                            self.refresh_usage();
                            send(Response::Done);
                        }
                        Request::CheckAgents {} => send(Response::AgentChecks {
                            checks: self.check_agents_now(),
                        }),
                        Request::Resources {} => send(self.resources()),
                        Request::Stop {} => {
                            send(Response::Done);
                            stop_requested = true;
                            break;
                        }
                        Request::Focus {} => {
                            if let Some((hosted, viewer)) = &attached {
                                self.tracking_phone(hosted, || hosted.focus(*viewer));
                            }
                        }
                        Request::Interact {} => {
                            self.mark_interacted(&identity);
                        }
                        Request::Device { name, id, kind } => {
                            let unique = id.unwrap_or_else(|| name.clone());
                            device = Some(name);
                            identity = DeviceIdentity::Remote { id: unique, kind };
                        }
                        Request::Pair { .. } => send(Response::error(
                            ErrorCode::BadRequest,
                            "pairing is for other devices, through remote control",
                        )),
                        Request::Unpair {} => send(Response::error(
                            ErrorCode::BadRequest,
                            "unpairing is for other devices, through remote control",
                        )),
                        Request::RemoteStatus {} => send(self.remote_status(self.has_phones())),
                        Request::RemoteSet { .. } => send(self.remote_set()),
                        Request::RemotePair {} => {
                            send(self.remote_pair(tx.clone(), connection));
                        }
                        Request::RemoteDevices {} => send(self.remote_devices()),
                        Request::RemoteRemove { device } => send(self.remote_remove(&device)),
                        Request::ListFolder { path } => send(folders::list(&path)),
                        Request::FindFolders {} => folders::find(tx.clone()),
                    }
                }
            }
        }

        if let Some((hosted, viewer)) = attached {
            self.tracking_phone(&hosted, || hosted.detach(viewer));
        }
        // A pairing code this client showed stops working with it (add-remote-gateway D13).
        self.remote_client_left(connection);
        // A client that is gone no longer counts as watching, so usage reads stop now
        // rather than after the next failed send.
        lock(&self.subscribers).retain(|subscriber| subscriber.connection != connection);
        let _ = tx.send(Outgoing::Close);
        drop(tx);
        let _ = writer.join();
        if stop_requested {
            self.shutdown("stop requested");
        }
    }

    // ---- requests --------------------------------------------------------------

    /// Records `actor` as the last device that deliberately interacted with this host,
    /// telling subscribed clients whenever ownership changes (add-phone-notifications D1).
    fn mark_interacted(&self, actor: &DeviceIdentity) {
        let mut last = lock(&self.last_device);
        if *last == *actor {
            return;
        }
        *last = actor.clone();
        let mut subscribers = lock(&self.subscribers);
        subscribers.retain(|subscriber| {
            let here = subscriber.identity == *last;
            subscriber
                .tx
                .send(Outgoing::Frame(Frame::response(&Response::LastDevice {
                    here,
                })))
                .is_ok()
        });
    }

    /// Every session, packed into either one `Response::Sessions` or sequential
    /// `Response::SessionsChunk` frames below `MAX_PAYLOAD` (protocol 18).
    /// Probes each unique non-empty folder once and caches the result.
    fn list_frames(&self, device: Option<&str>) -> OpResult<Vec<Response>> {
        let rows = lock(&self.store).list().map_err(storage_error)?;
        let probed = probe_unique_folders(&rows);
        lock(&self.folder_cache).extend(probed.iter().map(|(k, &v)| (k.clone(), v)));
        let mut sessions: Vec<SessionInfo> = rows
            .into_iter()
            .map(|row| {
                let exists = row.cwd.is_empty() || probed.get(&row.cwd).copied().unwrap_or(true);
                seen_from(self.describe_with_folder(row, exists), device)
            })
            .collect();
        sessions.extend(lock(&self.outside).unlinked.iter().cloned());
        Ok(hq_protocol::pack_session_chunks(sessions, self.groups()?))
    }

    /// Refreshes cached `folder_exists` values off the hot path (background outside loop)
    /// and notifies subscribers if any sidebar session's folder appeared or disappeared.
    pub(super) fn refresh_folder_cache(&self) {
        let Ok(rows) = lock(&self.store).list() else {
            return;
        };
        let probed = probe_unique_folders(&rows);
        let mut flipped_cwds = HashSet::new();
        {
            let mut cache = lock(&self.folder_cache);
            for (cwd, exists) in &probed {
                if cache.insert(cwd.clone(), *exists) != Some(*exists) {
                    flipped_cwds.insert(cwd.clone());
                }
            }
        }
        if flipped_cwds.is_empty() {
            return;
        }
        for row in rows {
            if row.sidebar_added_at.is_some() && flipped_cwds.contains(&row.cwd) {
                self.broadcast(&row.id);
            }
        }
    }

    fn info(&self, id: &str) -> OpResult<SessionInfo> {
        let row = lock(&self.store)
            .get(id)
            .map_err(storage_error)?
            .ok_or_else(|| not_found(id))?;
        Ok(self.describe(row))
    }

    /// A row as clients see it: plus whether it runs here, the agent's title (kept in
    /// memory only), and any outside process running its conversation. Reads `folder_exists`
    /// from the deduplicated cache so hot PTY/status broadcasts never touch the filesystem.
    fn describe(&self, row: SessionRow) -> SessionInfo {
        let folder_exists = row.cwd.is_empty()
            || lock(&self.folder_cache)
                .get(&row.cwd)
                .copied()
                .unwrap_or(true);
        self.describe_with_folder(row, folder_exists)
    }

    pub(super) fn describe_with_folder(&self, row: SessionRow, folder_exists: bool) -> SessionInfo {
        let (live, phone, (background, review)) = match lock(&self.live).get(&row.id) {
            Some(hosted) => (true, hosted.phone_in_use(), hosted.work()),
            None => (false, None, Default::default()),
        };
        let title = row.agent_session_id.as_ref().and_then(|conversation| {
            lock(&self.titles)
                .get(&(row.agent, conversation.clone()))
                .cloned()
        });
        let external = if live {
            None
        } else {
            lock(&self.outside).linked.get(&row.id).cloned()
        };
        let starting = self.is_starting(&row.id);
        let start_error = self.start_error(&row.id);
        let offered = match row.origin {
            Origin::Hosted => true,
            Origin::History => row.agent_session_id.as_ref().is_some_and(|conversation| {
                lock(&self.offered).contains(&(row.agent, conversation.clone()))
            }),
        };
        SessionInfo {
            id: row.id,
            agent: row.agent,
            cwd: row.cwd,
            name: row.name,
            agent_session_id: row.agent_session_id,
            status: row.status,
            needs_reason: row.needs_reason,
            created_at: row.created_at,
            last_activity_at: row.last_activity_at,
            ended_at: row.ended_at,
            live,
            origin: match row.origin {
                Origin::Hosted => hq_protocol::Origin::Hosted,
                Origin::History => hq_protocol::Origin::History,
            },
            title,
            external,
            in_sidebar: row.sidebar_added_at.is_some(),
            group: row.group_id,
            owner_named: row.owner_named,
            starting,
            start_error,
            offered,
            phone,
            background,
            review,
            folder_exists,
        }
    }

    fn create(
        self: &Arc<Self>,
        agent: Agent,
        cwd: &str,
        args: Vec<String>,
        term: Option<String>,
        name: Option<String>,
        group: Option<i64>,
    ) -> OpResult<SessionInfo> {
        self.refuse_while_stopping()?;
        if let Some(group) = group {
            self.group_row(group)?;
        }
        let folder = canonical_folder(cwd)?;
        let program = self.resolve_agent(agent)?;
        let id = uuid::Uuid::new_v4().to_string();
        let (name, owner_named) = match name.map(|name| name.trim().to_owned()) {
            Some(name) if !name.is_empty() => {
                self.ensure_name_free(&name)?;
                (name, true)
            }
            _ => (
                lock(&self.store)
                    .next_default_name(agent)
                    .map_err(storage_error)?,
                false,
            ),
        };
        let spawned = self.spawn(SpawnPlan {
            id: &id,
            agent,
            folder: &folder,
            program,
            conversation: Conversation::New { id: &id },
            extra_args: args,
            term,
        })?;
        let now = now_ms();
        let row = SessionRow {
            id: id.clone(),
            agent,
            cwd: folder.clone(),
            name,
            // Providers supporting a host-chosen session id take `id` up front (`--session-id`).
            agent_session_id: agent.capabilities().chosen_session_id.then(|| id.clone()),
            status: Status::Done,
            needs_reason: None,
            created_at: now,
            last_activity_at: now,
            ended_at: None,
            origin: Origin::Hosted,
            // Sessions started in Headquarter join the sidebar on their own.
            sidebar_added_at: Some(now),
            group_id: group,
            owner_named,
            interrupted_at: None,
        };
        if let Err(error) = lock(&self.store).insert(&row) {
            spawned.reap();
            return Err(storage_error(error));
        }
        lock(&self.folder_cache).insert(folder, true);
        self.start(spawned);
        self.log.line(&format!(
            "session started id={id} agent={agent} resume=false"
        ));
        self.broadcast(&id);
        Ok(self.describe(row))
    }

    fn resume(
        self: &Arc<Self>,
        reference: &str,
        term: Option<String>,
        relocated_cwd: Option<&str>,
    ) -> OpResult<SessionInfo> {
        self.refuse_while_stopping()?;
        let mut row = self.resolve(reference)?;
        let _reserved = {
            let live = lock(&self.live);
            let mut resuming = lock(&self.resuming);
            if live.contains_key(&row.id) || resuming.contains(&row.id) {
                return Err(fail(
                    ErrorCode::AlreadyLive,
                    format!("session `{}` is already running; attach to it", row.name),
                ));
            }
            resuming.insert(row.id.clone());
            Reservation::new(&self.resuming, row.id.clone(), None)
        };
        let mut relocated_target: Option<String> = None;
        if let Some(target_raw) = relocated_cwd {
            let target = canonical_folder(target_raw)?;
            let existing_cwd = Path::new(&row.cwd)
                .canonicalize()
                .ok()
                .map(|path| path.to_string_lossy().into_owned())
                .unwrap_or_else(|| row.cwd.clone());
            if target != existing_cwd {
                if row.agent.capabilities().folder_locked_history {
                    return Err(fail(
                        ErrorCode::BadRequest,
                        "Claude Code ties conversations to their original folder. Move the folder back to resume it, or start a new session.",
                    ));
                }
                row.cwd = target.clone();
                relocated_target = Some(target);
            }
        }
        let folder = canonical_folder(&row.cwd)?;
        let program = self.resolve_agent(row.agent)?;
        let row = self.follow_continuation(row);
        self.refuse_running_claude(&row, &program)?;
        if let Some(external) = lock(&self.outside).linked.get(&row.id) {
            let pid = external
                .pid
                .map_or_else(|| "unknown".to_owned(), |pid| pid.to_string());
            return Err(fail(
                ErrorCode::ExternalLive,
                format!(
                    "session `{}` is running in another terminal (pid {pid}); close it there first",
                    row.name
                ),
            ));
        }
        let saved = conversation_saved(row.agent, row.agent_session_id.as_deref());
        let conversation = match row.agent_session_id.as_deref() {
            // Claude Code saves a conversation only once it has a message, and refuses to
            // resume one it never saved: start it afresh under the same id, as empty as
            // it was (add-inactive-sessions D7).
            Some(id) if !saved => Conversation::New { id },
            id => Conversation::Resume(id),
        };
        let spawned = self.spawn(SpawnPlan {
            id: &row.id,
            agent: row.agent,
            folder: &folder,
            program,
            conversation,
            extra_args: Vec::new(),
            term,
        })?;
        // A session resumed in Headquarter is in use there, so it joins the sidebar.
        // Persist any folder relocation only once spawn succeeds so a refused or failed
        // resume never mutates stored `cwd`.
        let now = now_ms();
        let stored = {
            let store = lock(&self.store);
            let relocate = match relocated_target.as_deref() {
                Some(target) => store.update_cwd(&row.id, target),
                None => Ok(()),
            };
            relocate
                .and_then(|()| store.reactivate(&row.id))
                .and_then(|()| store.add_to_sidebar(std::slice::from_ref(&row.id), now))
        };
        if let Err(error) = stored {
            spawned.reap();
            return Err(storage_error(error));
        }
        lock(&self.folder_cache).insert(folder, true);
        self.start(spawned);
        drop(_reserved);
        self.clear_start_error(&row.id);
        self.log.line(&format!(
            "session started id={} agent={} resume=true known_conversation={} saved={saved}",
            row.id,
            row.agent,
            row.agent_session_id.is_some()
        ));
        self.broadcast(&row.id);
        self.info(&row.id)
    }

    /// The executable for `agent`: the settings file's pin, else discovery across the
    /// process `PATH`, the login-shell `PATH`, and the platform's install folders.
    /// Stops `reference`'s conversation in Claude Code's background, by the background id
    /// `claude stop` takes (not the conversation id, which it does not match), waits until
    /// Claude Code no longer lists it, then resumes it here (fix-claude-conversations D3).
    fn bring_in(self: &Arc<Self>, reference: &str, term: Option<String>) -> OpResult<SessionInfo> {
        self.refuse_while_stopping()?;
        let row = self.follow_continuation(self.resolve(reference)?);
        let claude = self.resolve_agent(row.agent)?;
        let Some(conversation) = row.agent_session_id.clone() else {
            return self.resume(reference, term, None);
        };
        *lock(&self.claude_running) = None;
        let running = external::claude_running(&claude)
            .map_err(|error| fail(ErrorCode::SpawnFailed, error))?;
        let background = running.iter().find(|session| {
            session.background && session.session_id.as_deref() == Some(conversation.as_str())
        });
        if let Some(job) = background.and_then(|session| session.background_id.clone()) {
            self.log
                .line(&format!("bringing in id={} from background", row.id));
            external::claude_stop(&claude, &job)
                .map_err(|error| fail(ErrorCode::SpawnFailed, error))?;
            let deadline = Instant::now() + BACKGROUND_STOP_WAIT;
            loop {
                let still = external::claude_running(&claude).is_ok_and(|running| {
                    running
                        .iter()
                        .any(|session| session.session_id.as_deref() == Some(conversation.as_str()))
                });
                if !still {
                    break;
                }
                if Instant::now() >= deadline {
                    return Err(fail(
                        ErrorCode::RunningInBackground,
                        format!(
                            "session `{}` is still running in Claude Code's background",
                            row.name
                        ),
                    ));
                }
                thread::sleep(Duration::from_millis(250));
            }
            lock(&self.outside).linked.remove(&row.id);
        }
        *lock(&self.claude_running) = None;
        self.resume(reference, term, None)
    }

    /// Claude Code's running conversations, asked at most every few seconds: a host start
    /// resumes several sessions in a row, and each ask costs about a second.
    fn claude_running(&self, claude: &Path) -> Result<Vec<external::ExternalSession>, String> {
        let mut cached = lock(&self.claude_running);
        if let Some((at, running)) = cached.as_ref()
            && at.elapsed() < CLAUDE_RUNNING_REUSE
        {
            return Ok(running.clone());
        }
        let running = external::claude_running(claude)?;
        *cached = Some((Instant::now(), running.clone()));
        Ok(running)
    }

    /// A Claude session that never saw its agent continue its conversation resumes the
    /// newest continuation instead, and keeps it (fix-claude-conversations D1).
    fn follow_continuation(&self, mut row: SessionRow) -> SessionRow {
        let (Agent::Claude, Some(stored)) = (row.agent, row.agent_session_id.as_deref()) else {
            return row;
        };
        let Some(projects) = claude_projects() else {
            return row;
        };
        let latest = hq_signals::history::claude_latest_conversation(&projects, stored);
        if latest == stored {
            return row;
        }
        self.record_conversation(row.agent, &row.id, &latest);
        self.log
            .line(&format!("conversation continued id={}", row.id));
        row.agent_session_id = Some(latest);
        row
    }

    /// Claude Code refuses to resume a conversation it is running already, in a terminal or
    /// in its own background daemon: say which, instead of starting an agent that exits at
    /// once (fix-claude-conversations D3). If Claude Code cannot be asked, the resume goes on.
    fn refuse_running_claude(&self, row: &SessionRow, claude: &Path) -> OpResult<()> {
        let (Agent::Claude, Some(conversation)) = (row.agent, row.agent_session_id.as_deref())
        else {
            return Ok(());
        };
        // Only a saved conversation can be running anywhere.
        if !conversation_saved(row.agent, Some(conversation)) {
            return Ok(());
        }
        let running = match self.claude_running(claude) {
            Ok(running) => running,
            Err(error) => {
                self.log
                    .line(&format!("claude agents unavailable before resume: {error}"));
                return Ok(());
            }
        };
        let Some(found) = running
            .iter()
            .find(|session| session.session_id.as_deref() == Some(conversation))
        else {
            return Ok(());
        };
        let pid = found
            .pid
            .map_or_else(|| "unknown".to_owned(), |pid| pid.to_string());
        if found.background {
            self.log.line(&format!(
                "resume refused id={} running in background",
                row.id
            ));
            return Err(fail(
                ErrorCode::RunningInBackground,
                format!(
                    "session `{}` is running in Claude Code's background (pid {pid})",
                    row.name
                ),
            ));
        }
        Err(fail(
            ErrorCode::ExternalLive,
            format!(
                "session `{}` is running in another terminal (pid {pid}); close it there first",
                row.name
            ),
        ))
    }

    fn resolve_agent(&self, agent: Agent) -> OpResult<PathBuf> {
        let settings = lock(&self.settings)
            .current()
            .map_err(|error| fail(ErrorCode::Settings, error.to_string()))?;
        if !settings.agent_enabled(agent.id()) {
            return Err(fail(
                ErrorCode::AgentDisabled,
                format!("`{agent}` is turned off in the settings file"),
            ));
        }
        let Some(known) = hq_discovery::known(agent.id()) else {
            return Err(fail(
                ErrorCode::AgentNotFound,
                format!("`{agent}` is not a known agent"),
            ));
        };
        let context = SearchContext::current(self.platform.clone(), lock(&self.login_path).clone());
        let report = hq_discovery::search(&context, known, settings.agent_path(agent.id()));
        if let Some(problem) = report.pin_problem {
            return Err(fail(ErrorCode::AgentNotFound, problem));
        }
        report.used_path().map(Path::to_owned).ok_or_else(|| {
            const SHOWN: usize = 8;
            let mut searched: Vec<String> = report
                .searched
                .iter()
                .take(SHOWN)
                .map(|folder| folder.display().to_string())
                .collect();
            if report.searched.len() > SHOWN {
                searched.push(format!("and {} more", report.searched.len() - SHOWN));
            }
            fail(
                ErrorCode::AgentNotFound,
                format!(
                    "`{}` was not found. Searched: {}",
                    agent.binary(),
                    searched.join(", ")
                ),
            )
        })
    }

    /// Claude Code's executable for the outside scan. Found like an agent to host, but
    /// without the enabled check: a turned-off agent can still run elsewhere.
    fn locate_claude(&self) -> Option<PathBuf> {
        let pinned = lock(&self.settings)
            .current()
            .ok()
            .and_then(|settings| settings.agent_path("claude").map(Path::to_owned));
        let context = SearchContext::current(self.platform.clone(), lock(&self.login_path).clone());
        hq_discovery::search(&context, hq_discovery::known("claude")?, pinned.as_deref())
            .used_path()
            .map(Path::to_owned)
    }

    pub(super) fn login_path_is_settled(&self) -> bool {
        *lock(&self.login_path_settled.0)
    }

    pub(super) fn wait_for_login_path(&self) {
        let max_wait = hq_discovery::shell::LOGIN_SHELL_TIMEOUT + Duration::from_secs(1);
        let settled = lock(&self.login_path_settled.0);
        if *settled {
            return;
        }
        let _ = self
            .login_path_settled
            .1
            .wait_timeout_while(settled, max_wait, |done| !*done);
    }

    fn mark_login_path_settled(&self) {
        *lock(&self.login_path_settled.0) = true;
        self.login_path_settled.1.notify_all();
    }

    /// A desktop-launched host lacks the shell's `PATH`, so learn it once.
    fn capture_login_path(self: Arc<Self>) {
        let allowed = lock(&self.settings)
            .current()
            .map_or(true, |settings| settings.login_shell);
        if !allowed {
            self.log.line("login shell PATH skipped by settings");
            self.mark_login_path_settled();
            return;
        }
        let path = hq_discovery::shell::login_shell_path(hq_discovery::shell::LOGIN_SHELL_TIMEOUT);
        self.log.line(&format!(
            "login shell PATH {}",
            if path.is_some() {
                "captured"
            } else {
                "unavailable"
            }
        ));
        if let Some(path) = &path {
            hq_discovery::shell::remember_login_path(path);
        }
        *lock(&self.login_path) = path;
        self.mark_login_path_settled();
    }

    fn ensure_name_free(&self, name: &str) -> OpResult<()> {
        if lock(&self.store).name_taken(name).map_err(storage_error)? {
            return Err(fail(
                ErrorCode::BadRequest,
                format!("the name `{name}` is already used by another session"),
            ));
        }
        Ok(())
    }

    fn refuse_while_stopping(&self) -> OpResult<()> {
        if self.stopping.load(Ordering::SeqCst) {
            return Err(fail(
                ErrorCode::Stopping,
                "the Headquarter host is stopping; try again in a moment",
            ));
        }
        Ok(())
    }

    /// Renames a session. A blank name gives back a generated one, so the agent's own
    /// title shows again.
    fn rename(&self, reference: &str, name: &str) -> OpResult<()> {
        let name = name.trim();
        let row = self.resolve(reference)?;
        if name.is_empty() {
            if !row.owner_named {
                return Ok(());
            }
            let store = lock(&self.store);
            let generated = store.next_default_name(row.agent).map_err(storage_error)?;
            store
                .rename(&row.id, &generated, false)
                .map_err(storage_error)?;
        } else {
            if row.name == name && row.owner_named {
                return Ok(());
            }
            if row.name != name {
                self.ensure_name_free(name)?;
            }
            lock(&self.store)
                .rename(&row.id, name, true)
                .map_err(storage_error)?;
        }
        self.broadcast(&row.id);
        Ok(())
    }

    /// All or nothing: every reference is checked before the sidebar changes.
    fn add_to_sidebar(&self, references: &[String]) -> OpResult<()> {
        let unlinked = lock(&self.outside).unlinked.clone();
        let ids = self.resolve_all(references, |reference| {
            match unlinked.iter().find(|session| session.id == reference) {
                Some(outside) => Err(fail(
                    ErrorCode::NotAddable,
                    format!(
                        "`{}` runs in another terminal with no known conversation yet; it can be added once its conversation is known",
                        outside.name
                    ),
                )),
                None => self.resolve(reference).map(|row| row.id),
            }
        })?;
        lock(&self.store)
            .add_to_sidebar(&ids, now_ms())
            .map_err(storage_error)?;
        self.log
            .line(&format!("sidebar added ids={}", ids.join(",")));
        for id in &ids {
            self.broadcast(id);
        }
        Ok(())
    }

    fn remove_from_sidebar(&self, references: &[String]) -> OpResult<()> {
        let ids = self.resolve_all(references, |reference| {
            self.resolve(reference).map(|row| row.id)
        })?;
        lock(&self.store)
            .remove_from_sidebar(&ids)
            .map_err(storage_error)?;
        // Which rows leave the sidebar, so a row that vanishes can be traced
        // (fix-claude-conversations D5). Ids only.
        self.log
            .line(&format!("sidebar removed ids={}", ids.join(",")));
        for id in &ids {
            self.end_shell(id);
            self.delete_uploads(id);
            self.settle_start(id);
            self.clear_start_error(id);
            self.broadcast(id);
        }
        Ok(())
    }

    /// Resolves every reference, or fails naming each one that does not resolve.
    fn resolve_all(
        &self,
        references: &[String],
        resolve: impl Fn(&str) -> OpResult<String>,
    ) -> OpResult<Vec<String>> {
        if references.is_empty() {
            return Err(fail(ErrorCode::BadRequest, "name at least one session"));
        }
        let mut ids = Vec::new();
        let mut problems: Vec<(ErrorCode, String)> = Vec::new();
        for reference in references {
            match resolve(reference) {
                Ok(id) => ids.push(id),
                Err(error) => match *error {
                    Response::Error { code, message } => problems.push((code, message)),
                    other => problems.push((ErrorCode::BadRequest, format!("{other:?}"))),
                },
            }
        }
        match problems.first() {
            None => Ok(ids),
            Some((code, _)) => {
                let messages: Vec<String> = problems
                    .iter()
                    .map(|(_, message)| message.clone())
                    .collect();
                Err(fail(*code, messages.join("; ")))
            }
        }
    }

    // ---- groups ----------------------------------------------------------------

    fn groups(&self) -> OpResult<Vec<GroupInfo>> {
        let rows = lock(&self.store).groups().map_err(storage_error)?;
        Ok(rows
            .into_iter()
            .map(|row| GroupInfo {
                id: row.id,
                name: row.name,
                collapsed: row.collapsed,
                color: row.color,
            })
            .collect())
    }

    fn group_row(&self, id: i64) -> OpResult<hq_store::GroupRow> {
        lock(&self.store)
            .group(id)
            .map_err(storage_error)?
            .ok_or_else(|| fail(ErrorCode::NotFound, format!("no group has id {id}")))
    }

    fn new_group(&self, name: Option<&str>, session: Option<&str>) -> OpResult<GroupInfo> {
        let member = session
            .map(|reference| self.sidebar_member(reference))
            .transpose()?;
        let name = match name {
            Some(name) => hq_protocol::group_name(name).map_err(bad_request)?,
            None => {
                let existing = self.groups()?;
                hq_protocol::default_group_name(existing.iter().map(|group| group.name.as_str()))
            }
        };
        let id = {
            let store = lock(&self.store);
            let id = store.create_group(&name, now_ms()).map_err(storage_error)?;
            if let Some(member) = &member {
                store
                    .set_session_group(member, Some(id))
                    .map_err(storage_error)?;
            }
            id
        };
        self.broadcast_groups()?;
        if let Some(member) = &member {
            self.broadcast(member);
        }
        Ok(GroupInfo {
            id,
            name,
            collapsed: false,
            color: None,
        })
    }

    fn rename_group(&self, id: i64, name: &str) -> OpResult<()> {
        self.group_row(id)?;
        let name = hq_protocol::group_name(name).map_err(bad_request)?;
        lock(&self.store)
            .rename_group(id, &name)
            .map_err(storage_error)?;
        self.broadcast_groups()
    }

    /// Deletes the group; its sessions stay in the sidebar, in no group.
    fn delete_group(&self, id: i64) -> OpResult<()> {
        self.group_row(id)?;
        let members: Vec<String> = {
            let store = lock(&self.store);
            let members = store
                .list()
                .map_err(storage_error)?
                .into_iter()
                .filter(|row| row.group_id == Some(id))
                .map(|row| row.id)
                .collect();
            store.delete_group(id).map_err(storage_error)?;
            members
        };
        self.broadcast_groups()?;
        for member in &members {
            self.broadcast(member);
        }
        Ok(())
    }

    fn move_group(&self, id: i64, before: Option<i64>) -> OpResult<()> {
        self.group_row(id)?;
        if let Some(before) = before {
            self.group_row(before)?;
        }
        lock(&self.store)
            .move_group(id, before)
            .map_err(storage_error)?;
        self.broadcast_groups()
    }

    fn collapse_group(&self, id: i64, collapsed: bool) -> OpResult<()> {
        self.group_row(id)?;
        lock(&self.store)
            .set_group_collapsed(id, collapsed)
            .map_err(storage_error)?;
        self.broadcast_groups()
    }

    /// Picks a group's colour from the palette, or `None` for automatic.
    fn set_group_color(&self, id: i64, color: Option<&str>) -> OpResult<()> {
        self.group_row(id)?;
        if let Some(name) = color
            && hq_protocol::GroupColor::from_name(name).is_none()
        {
            return Err(bad_request(format!("`{name}` is not a group colour")));
        }
        lock(&self.store)
            .set_group_color(id, color)
            .map_err(storage_error)?;
        self.broadcast_groups()
    }

    fn set_group(&self, reference: &str, group: Option<i64>) -> OpResult<()> {
        let member = self.sidebar_member(reference)?;
        if let Some(group) = group {
            self.group_row(group)?;
        }
        lock(&self.store)
            .set_session_group(&member, group)
            .map_err(storage_error)?;
        self.broadcast(&member);
        Ok(())
    }

    /// The id of a session in the sidebar; groups hold sidebar sessions only.
    fn sidebar_member(&self, reference: &str) -> OpResult<String> {
        let row = self.resolve(reference)?;
        if row.sidebar_added_at.is_none() {
            return Err(fail(
                ErrorCode::BadRequest,
                format!("`{}` is not in the sidebar; add it first", row.name),
            ));
        }
        Ok(row.id)
    }

    fn broadcast_groups(&self) -> OpResult<()> {
        let frame = Frame::response(&Response::GroupsChanged {
            groups: self.groups()?,
        });
        lock(&self.subscribers)
            .retain(|subscriber| subscriber.tx.send(Outgoing::Frame(frame.clone())).is_ok());
        Ok(())
    }

    /// Clears "done, not read yet" for a running session; anything else is unchanged.
    fn seen(self: &Arc<Self>, reference: &str) -> OpResult<()> {
        let row = self.resolve(reference)?;
        let hosted = lock(&self.live).get(&row.id).cloned();
        if let Some(hosted) = hosted {
            // Seeing a session reads it; it is not asking the agent for anything.
            hosted.mark_viewed();
            self.refresh(&hosted);
        }
        Ok(())
    }

    fn kill(&self, reference: &str) -> OpResult<()> {
        let hosted = self.live_session(reference)?;
        hosted.kill();
        Ok(())
    }

    /// A session by exact id, unique name, or unique id prefix.
    fn resolve(&self, reference: &str) -> OpResult<SessionRow> {
        let rows = lock(&self.store).list().map_err(storage_error)?;
        if let Some(row) = rows.iter().find(|row| row.id == reference) {
            return Ok(row.clone());
        }
        let by_name: Vec<&SessionRow> = rows.iter().filter(|row| row.name == reference).collect();
        let candidates = if by_name.is_empty() && reference.len() >= MIN_ID_PREFIX {
            rows.iter()
                .filter(|row| row.id.starts_with(reference))
                .collect()
        } else {
            by_name
        };
        match candidates.as_slice() {
            [only] => Ok((*only).clone()),
            [] => Err(not_found(reference)),
            several => Err(fail(
                ErrorCode::Ambiguous,
                format!(
                    "`{reference}` matches {} sessions; use more of the id",
                    several.len()
                ),
            )),
        }
    }

    fn live_session(&self, reference: &str) -> OpResult<Arc<Hosted>> {
        let row = self.resolve(reference)?;
        lock(&self.live).get(&row.id).cloned().ok_or_else(|| {
            fail(
                ErrorCode::NotLive,
                format!(
                    "session `{}` is not running; use `hq resume {}`",
                    row.name, row.name
                ),
            )
        })
    }

    // ---- hosting ---------------------------------------------------------------

    fn spawn(&self, plan: SpawnPlan<'_>) -> OpResult<Spawned> {
        let failed = |what: &str, error: &dyn std::fmt::Display| {
            fail(ErrorCode::SpawnFailed, format!("{what}: {error}"))
        };
        let owner = OwnerSettings::discover(Path::new(plan.folder));
        let mut spec = adapters::launch_spec(
            plan.agent,
            &LaunchContext {
                helper_exe: &self.helper_exe,
                hook_socket: &self.paths.hook_socket,
                conversation: plan.conversation,
                background: hq_signals::background::read_in(&self.paths.dir),
            },
            &owner,
        );
        let configured_args = lock(&self.settings)
            .current()
            .ok()
            .map(|settings| settings.agent_extra_args(plan.agent.id()).to_vec())
            .unwrap_or_default();
        let (safe_args, skipped_args) = filter_extra_args(plan.agent, &configured_args);
        if !skipped_args.is_empty() {
            self.log.line(&format!(
                "ignoring reserved extra_args agent={} flags={}",
                plan.agent,
                skipped_args.join(",")
            ));
        }
        spec.args.extend(safe_args);
        spec.args.extend(plan.extra_args);

        let pair = native_pty_system()
            .openpty(PtySize {
                rows: 24,
                cols: 80,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|error| failed("cannot open a pseudo-terminal", &error))?;
        let mut command = CommandBuilder::new(&plan.program);
        command.args(&spec.args);
        command.cwd(plan.folder);
        for marker in adapters::PARENT_SESSION_MARKERS {
            command.env_remove(marker);
        }
        command.env(SESSION_ENV, plan.id);
        command.env("TERM", plan.term.as_deref().unwrap_or("xterm-256color"));
        command.env("COLORTERM", "truecolor");
        command.env(LINKS_ENV.0, LINKS_ENV.1);
        command.env("PATH", hq_discovery::shell::agent_path(&plan.program));
        if let Some((name, value)) = hq_discovery::shell::missing_utf8_locale() {
            command.env(name, value);
        }
        let child = pair
            .slave
            .spawn_command(command)
            .map_err(|error| failed(&format!("cannot start {}", plan.agent), &error))?;
        drop(pair.slave);
        let reader = match pair.master.try_clone_reader() {
            Ok(reader) => reader,
            Err(error) => {
                drop(pair.master);
                reap_child(child);
                return Err(failed("pty reader", &error));
            }
        };
        let writer = match pair.master.take_writer() {
            Ok(writer) => writer,
            Err(error) => {
                drop(reader);
                drop(pair.master);
                reap_child(child);
                return Err(failed("pty writer", &error));
            }
        };
        let now = now_ms();
        let hosted = Arc::new(Hosted::new(HostedParts {
            log: self.log.clone(),
            id: plan.id.to_owned(),
            agent: plan.agent,
            cwd: plan.folder.to_owned(),
            started_at_ms: now,
            writer,
            master: pair.master,
            killer: child.clone_killer(),
            pid: child.process_id(),
            tracker: SessionTracker::new(spec.structured, Thresholds::default(), now),
            conversation_known: match plan.conversation {
                Conversation::New { .. } => plan.agent.capabilities().chosen_session_id,
                Conversation::Resume(id) => id.is_some(),
            },
            conversation: match plan.conversation {
                Conversation::New { id } | Conversation::Resume(Some(id)) => Some(id.to_owned()),
                Conversation::Resume(None) => None,
            },
            shell: false,
        }));
        Ok(Spawned {
            hosted,
            reader,
            child,
        })
    }

    fn start(self: &Arc<Self>, spawned: Spawned) {
        let Spawned {
            hosted,
            reader,
            mut child,
        } = spawned;
        lock(&self.live).insert(hosted.id.clone(), Arc::clone(&hosted));
        {
            let host = Arc::clone(self);
            let hosted = Arc::clone(&hosted);
            thread::spawn(move || host.pump_output(&hosted, reader));
        }
        let host = Arc::clone(self);
        thread::spawn(move || {
            let exit_code = child.wait().ok().map(|status| status.exit_code());
            host.on_exit(&hosted, exit_code);
        });
    }

    fn pump_output(self: &Arc<Self>, hosted: &Arc<Hosted>, mut reader: Box<dyn Read + Send>) {
        let mut scanner = Scanner::new();
        let mut buffer = [0u8; 16 * 1024];
        let mut last_activity_ms = 0;
        loop {
            let count = match reader.read(&mut buffer) {
                Ok(0) | Err(_) => return,
                Ok(count) => count,
            };
            let chunk = &buffer[..count];
            let signals = scanner.feed(chunk);
            hosted.output(chunk);
            let now = now_ms();
            let mut work_changed = false;
            for signal in signals {
                if let TerminalSignal::ProgramStatus(status) = &signal {
                    work_changed |= hosted.work_report(status, now);
                }
                if signal == TerminalSignal::ProgramStatusQuery {
                    hosted.write_to_agent(PROGRAM_STATUS_SUPPORT_REPLY);
                } else if let Some((source, event)) =
                    adapters::terminal_event(hosted.agent, &signal)
                {
                    if source == Source::ProgramStatus {
                        hosted.apply_program_status(event, now);
                    } else {
                        hosted.apply(event, now, "osc");
                    }
                }
            }
            if now.saturating_sub(last_activity_ms) >= OUTPUT_ACTIVITY_MS {
                last_activity_ms = now;
                hosted.apply(EventKind::OutputActivity, now, "output");
            }
            self.refresh(hosted);
            // A shell has no row to announce (add-session-shell-panel D3).
            if work_changed && !hosted.shell {
                self.broadcast(&hosted.id);
            }
        }
    }

    fn on_exit(&self, hosted: &Arc<Hosted>, exit_code: Option<u32>) {
        let now = now_ms();
        hosted.apply(EventKind::Ended, now, "process");
        let removed = {
            let mut live = lock(&self.live);
            if live
                .get(&hosted.id)
                .is_some_and(|current| Arc::ptr_eq(current, hosted))
            {
                live.remove(&hosted.id);
                true
            } else {
                false
            }
        };
        if !removed {
            hosted.end_viewers(exit_code);
            return;
        }
        self.forget_details(&hosted.id);
        if let Err(error) = lock(&self.store).end(&hosted.id, now) {
            self.log.line(&format!(
                "index update failed id={} error={error}",
                hosted.id
            ));
        }
        // Closed with the ✕: the session leaves the sidebar. Any other end keeps it there,
        // inactive, and a host stop marked it to start again (add-inactive-sessions D2).
        // Its shell ends either way.
        self.end_shell(&hosted.id);
        if self.is_starting(&hosted.id) && !self.stopping.load(Ordering::SeqCst) {
            let code = exit_code.map_or_else(|| "unknown".to_owned(), |code| code.to_string());
            self.fail_start(
                &hosted.id,
                format!("the agent exited as it started (code {code})"),
            );
        }
        if hosted.closing()
            && let Err(error) =
                lock(&self.store).remove_from_sidebar(std::slice::from_ref(&hosted.id))
        {
            self.log.line(&format!(
                "index update failed id={} error={error}",
                hosted.id
            ));
        }
        hosted.end_viewers(exit_code);
        self.log.line(&format!(
            "session ended id={} exit_code={}",
            hosted.id,
            exit_code.map_or_else(|| "unknown".to_owned(), |code| code.to_string())
        ));
        self.note_left_in_background(hosted);
        self.broadcast(&hosted.id);
    }

    /// Claude Code can keep a conversation running in its own background after the agent
    /// the host started ends; logged at once (ids only), so a later resume that is refused
    /// is not the first sign (fix-claude-conversations D3). Skipped while the host stops.
    fn note_left_in_background(&self, hosted: &Hosted) {
        if hosted.agent != Agent::Claude || self.stopping.load(Ordering::SeqCst) {
            return;
        }
        let (Some(conversation), Ok(claude)) =
            (hosted.conversation_id(), self.resolve_agent(Agent::Claude))
        else {
            return;
        };
        *lock(&self.claude_running) = None;
        let left = external::claude_running(&claude).is_ok_and(|running| {
            running.iter().any(|session| {
                session.background && session.session_id.as_deref() == Some(conversation.as_str())
            })
        });
        if left {
            self.log.line(&format!(
                "conversation still running in background id={}",
                hosted.id
            ));
        }
    }

    /// The session's shell, started first when none runs: the owner's login shell in
    /// the session's folder (add-session-shell-panel D1). Also returns the session's id.
    fn shell_for(self: &Arc<Self>, reference: &str) -> OpResult<(Arc<Hosted>, String)> {
        self.refuse_while_stopping()?;
        let row = self.resolve(reference)?;
        let _reserved = loop {
            let mut starting = lock(&self.starting_shells);
            if let Some(shell) = lock(&self.shells).get(&row.id) {
                return Ok((Arc::clone(shell), row.id));
            }
            if starting.insert(row.id.clone()) {
                break Reservation::new(
                    &self.starting_shells,
                    row.id.clone(),
                    Some(&self.shells_changed),
                );
            }
            let _guard = self
                .shells_changed
                .wait(starting)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
        };
        if !Path::new(&row.cwd).is_dir() {
            return Err(fail(
                ErrorCode::FolderNotFound,
                format!("the folder `{}` no longer exists", row.cwd),
            ));
        }
        let failed = |what: &str, error: &dyn std::fmt::Display| {
            fail(ErrorCode::SpawnFailed, format!("{what}: {error}"))
        };
        let program = std::env::var("SHELL")
            .ok()
            .filter(|shell| !shell.is_empty())
            .unwrap_or_else(|| "/bin/sh".to_owned());
        let pair = native_pty_system()
            .openpty(PtySize {
                rows: 24,
                cols: 80,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|error| failed("cannot open a pseudo-terminal", &error))?;
        let mut command = CommandBuilder::new(&program);
        command.arg("-l");
        command.cwd(&row.cwd);
        for marker in adapters::PARENT_SESSION_MARKERS {
            command.env_remove(marker);
        }
        command.env_remove(SESSION_ENV);
        command.env("TERM", "xterm-256color");
        command.env("COLORTERM", "truecolor");
        command.env(LINKS_ENV.0, LINKS_ENV.1);
        if let Some((name, value)) = hq_discovery::shell::missing_utf8_locale() {
            command.env(name, value);
        }
        let child = pair
            .slave
            .spawn_command(command)
            .map_err(|error| failed(&format!("cannot start {program}"), &error))?;
        drop(pair.slave);
        let reader = match pair.master.try_clone_reader() {
            Ok(reader) => reader,
            Err(error) => {
                drop(pair.master);
                reap_child(child);
                return Err(failed("pty reader", &error));
            }
        };
        let writer = match pair.master.take_writer() {
            Ok(writer) => writer,
            Err(error) => {
                drop(reader);
                drop(pair.master);
                reap_child(child);
                return Err(failed("pty writer", &error));
            }
        };
        let now = now_ms();
        let shell = Arc::new(Hosted::new(HostedParts {
            log: self.log.clone(),
            id: format!("{}:shell", row.id),
            agent: row.agent,
            cwd: row.cwd.clone(),
            started_at_ms: now,
            writer,
            master: pair.master,
            killer: child.clone_killer(),
            pid: child.process_id(),
            tracker: SessionTracker::new(false, Thresholds::default(), now),
            conversation_known: false,
            conversation: None,
            shell: true,
        }));
        lock(&self.shells).insert(row.id.clone(), Arc::clone(&shell));
        drop(_reserved);
        self.log.line(&format!("shell started session={}", row.id));
        let pump = Arc::clone(&shell);
        thread::spawn(move || {
            let mut reader = reader;
            let mut buffer = [0u8; 16 * 1024];
            while let Ok(count) = reader.read(&mut buffer) {
                if count == 0 {
                    break;
                }
                pump.output(&buffer[..count]);
            }
        });
        let host = Arc::clone(self);
        let session = row.id.clone();
        let ended = Arc::clone(&shell);
        let mut child = child;
        thread::spawn(move || {
            let exit_code = child.wait().ok().map(|status| status.exit_code());
            {
                let mut shells = lock(&host.shells);
                if shells
                    .get(&session)
                    .is_some_and(|known| Arc::ptr_eq(known, &ended))
                {
                    shells.remove(&session);
                }
            }
            ended.end_viewers(exit_code);
            host.log.line(&format!("shell ended session={session}"));
        });
        Ok((shell, row.id))
    }

    /// Hangs up the session's shell, if one runs.
    fn end_shell(&self, session: &str) {
        let shell = lock(&self.shells).get(session).cloned();
        if let Some(shell) = shell {
            shell.kill();
        }
    }

    /// Persists and announces a status change, and looks up the agent's own
    /// conversation id after its first completed turn.
    fn refresh(self: &Arc<Self>, hosted: &Arc<Hosted>) {
        // A shell has no status to track (add-session-shell-panel D3).
        if hosted.shell {
            return;
        }
        if hosted.has_reported() {
            self.settle_start(&hosted.id);
        }
        let now = now_ms();
        let Some(change) = hosted.status_change() else {
            return;
        };
        let status = change.status;
        let activity = change.is_activity().then_some(now);
        if let Err(error) =
            lock(&self.store).update_status(&hosted.id, status, change.reason, activity)
        {
            self.log.line(&format!(
                "index update failed id={} error={error}",
                hosted.id
            ));
        }
        let finished_turn = change.previous == Some(Status::Working)
            && matches!(status, Status::DoneUnread | Status::Done);
        if status == Status::DoneUnread || finished_turn {
            if hosted.agent == Agent::Codex {
                self.schedule_codex_conversation_refresh(hosted);
            } else {
                self.resolve_conversation(hosted);
            }
        }
        if finished_turn {
            match hosted.agent {
                Agent::Codex => self.codex_turn_ended(),
                Agent::Agy => self.agy_turn_ended(),
                Agent::Claude => {}
            }
        }
        self.broadcast(&hosted.id);
    }

    /// Runs Codex rollout rebinding off `pump_output`, deduplicated per session id so
    /// directory walks never stall PTY forwarding.
    fn schedule_codex_conversation_refresh(self: &Arc<Self>, hosted: &Arc<Hosted>) {
        if !lock(&self.codex_rebind_inflight).insert(hosted.id.clone()) {
            return;
        }
        let host = Arc::clone(self);
        let hosted = Arc::clone(hosted);
        thread::spawn(move || {
            host.refresh_codex_conversation(&hosted);
            lock(&host.codex_rebind_inflight).remove(&hosted.id);
        });
    }

    /// Re-checks a hosted Codex session's active rollout after a completed turn so `/new`
    /// rebinds `agent_session_id`, header details, and future `Resume` without stealing a
    /// rollout already owned by another live Codex session or an outside Codex process.
    fn refresh_codex_conversation(&self, hosted: &Arc<Hosted>) {
        let started_secs = hosted.started_at_ms / 1000;
        let candidates =
            lock(&self.codex_rollout_cache).candidates_in_home(&hosted.cwd, started_secs);
        if candidates.is_empty() {
            if !*lock(&hosted.conversation_known) {
                self.log
                    .line(&format!("conversation not found id={}", hosted.id));
            }
            return;
        }
        let (current, owned_elsewhere) = {
            let live_sessions: Vec<(String, Option<String>)> = lock(&self.live)
                .iter()
                .filter(|(id, _)| id.as_str() != hosted.id.as_str())
                .map(|(id, other)| (id.clone(), other.conversation_id()))
                .collect();
            let mut set = HashSet::new();
            let linked_ids: Vec<String> = {
                let outside = lock(&self.outside);
                for session in &outside.unlinked {
                    if session.agent == Agent::Codex
                        && let Some(conv) = &session.agent_session_id
                    {
                        set.insert(conv.clone());
                    }
                }
                outside
                    .linked
                    .keys()
                    .filter(|id| id.as_str() != hosted.id.as_str())
                    .cloned()
                    .collect()
            };
            let store = lock(&self.store);
            for id in linked_ids {
                if let Ok(Some(row)) = store.get(&id)
                    && row.agent == Agent::Codex
                    && let Some(conv) = row.agent_session_id
                {
                    set.insert(conv);
                }
            }
            for (id, live_conv) in live_sessions {
                if let Some(conv) = live_conv {
                    set.insert(conv);
                }
                if let Ok(Some(row)) = store.get(&id)
                    && row.agent == Agent::Codex
                    && let Some(conv) = row.agent_session_id
                {
                    set.insert(conv);
                }
            }
            let current = store
                .get(&hosted.id)
                .ok()
                .flatten()
                .and_then(|row| row.agent_session_id);
            (current, set)
        };
        let Some(found) = candidates
            .into_iter()
            .find(|candidate| !owned_elsewhere.contains(candidate))
        else {
            return;
        };
        let was_known = *lock(&hosted.conversation_known);
        *lock(&hosted.conversation_known) = true;
        if current.as_deref() == Some(found.as_str()) {
            return;
        }
        hosted.continue_in(&found);
        self.record_conversation(Agent::Codex, &hosted.id, &found);
        self.log.line(&format!(
            "conversation {} id={}",
            if was_known { "updated" } else { "found" },
            hosted.id
        ));
        self.send_details(&hosted.id, false);
        self.broadcast(&hosted.id);
    }

    /// Looked up after each completed turn until found: an agent writes its
    /// conversation file only once the first turn has started.
    fn resolve_conversation(&self, hosted: &Arc<Hosted>) {
        if *lock(&hosted.conversation_known) {
            return;
        }
        let started_secs = hosted.started_at_ms / 1000;
        let found = match hosted.agent {
            Agent::Codex => external::codex_conversation(&hosted.cwd, started_secs),
            Agent::Agy => external::agy_conversation_since(started_secs),
            Agent::Claude => None,
        };
        match found {
            Some(conversation) => {
                *lock(&hosted.conversation_known) = true;
                self.record_conversation(hosted.agent, &hosted.id, &conversation);
                self.log
                    .line(&format!("conversation found id={}", hosted.id));
            }
            None => self
                .log
                .line(&format!("conversation not found id={}", hosted.id)),
        }
    }

    /// Runs `change` on a session's viewers, and announces the session again when the
    /// phone in use for it changed (refine-in-use-elsewhere D2). A shell has no row.
    fn tracking_phone(&self, hosted: &Hosted, change: impl FnOnce()) {
        if hosted.shell {
            change();
            return;
        }
        let before = hosted.phone_in_use();
        change();
        if hosted.phone_in_use() != before {
            self.broadcast(&hosted.id);
        }
    }

    fn broadcast(&self, id: &str) {
        let Ok(session) = self.info(id) else {
            return;
        };
        self.send_change(session);
    }

    /// Sends a session's state to every subscriber; for entries the index does not
    /// keep, such as outside agents with no known conversation.
    fn send_change(&self, session: SessionInfo) {
        let frame = Frame::response(&Response::SessionChanged {
            session: session.clone(),
        });
        let mut own_device: Option<Frame> = None;
        lock(&self.subscribers).retain(|subscriber| {
            let frame = if session.phone.is_some() && subscriber.device == session.phone {
                own_device
                    .get_or_insert_with(|| {
                        Frame::response(&Response::SessionChanged {
                            session: seen_from(session.clone(), subscriber.device.as_deref()),
                        })
                    })
                    .clone()
            } else {
                frame.clone()
            };
            subscriber.tx.send(Outgoing::Frame(frame)).is_ok()
        });
    }

    // ---- hooks, time, signals, shutdown ---------------------------------------

    fn serve_hooks(self: Arc<Self>, listener: UnixListener) {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { continue };
            let host = Arc::clone(&self);
            thread::spawn(move || {
                for line in BufReader::new(stream).lines().map_while(Result::ok) {
                    host.hook_line(&line);
                }
            });
        }
    }

    fn hook_line(self: &Arc<Self>, line: &str) {
        let Ok(payload) = serde_json::from_str::<ForwardedPayload>(line) else {
            self.log.line("hook payload unreadable");
            return;
        };
        if payload.agent == hq_signals::helpers::DETAILS_KIND {
            if let Some(session) = &payload.session {
                self.details_reported(session, &payload.raw);
            }
            return;
        }
        if payload.agent == hq_signals::helpers::AGY_STATUS_KIND {
            if let Some(session) = &payload.session {
                self.agy_status_reported(session, &payload.raw);
            }
            return;
        }
        let Some(agent) = Agent::from_id(&payload.agent) else {
            self.log.line("hook payload for an unknown agent");
            return;
        };
        let now = now_ms();
        let Ok(raw) = serde_json::from_str::<serde_json::Value>(&payload.raw) else {
            self.log.line("hook payload rejected: invalid JSON");
            return;
        };
        let record = match hook::normalize_value(agent, &raw, now) {
            Ok(record) => record,
            Err(error) => {
                self.log.line(&format!("hook payload rejected: {error}"));
                return;
            }
        };
        let hook_name = raw["hook_event_name"].as_str();
        // `PostToolUseFailure` carries no status transition of its own, yet `WorkTracker`
        // still needs it to clear any pending background Bash/Monitor entry.
        let work_only =
            record.is_none() && agent == Agent::Claude && hook_name == Some("PostToolUseFailure");
        if record.is_none() && !work_only {
            return;
        }
        let session_id = record
            .as_ref()
            .and_then(|record| record.session_id.as_deref())
            .or_else(|| raw["session_id"].as_str().filter(|id| !id.is_empty()));
        let hosted = {
            let live = lock(&self.live);
            payload
                .session
                .as_deref()
                .and_then(|id| live.get(id).cloned())
                .or_else(|| session_id.and_then(|id| live.get(id).cloned()))
        };
        let Some(hosted) = hosted else {
            self.log.line("hook payload for no running session");
            return;
        };
        if agent == Agent::Claude
            && let (Some(pid), Some(ancestors)) = (hosted.pid, &payload.ancestors)
            && !ancestors.contains(&pid)
        {
            if hosted.log_foreign_now(now) {
                self.log
                    .line(&format!("hook from another conversation id={}", hosted.id));
            }
            return;
        }
        if let Some(conversation) = session_id {
            let start = record
                .as_ref()
                .is_some_and(|record| {
                    matches!(record.event, EventKind::Started | EventKind::Compacted)
                })
                .then(|| raw["source"].as_str().unwrap_or_default());
            if !self.own_report(&hosted, conversation, start, now) {
                return;
            }
        }
        let Some(name) = hook_name else {
            return;
        };
        if let Some(record) = record {
            hosted.apply_hook(record.event, now, &format!("hook:{name}"));
            if agent == Agent::Claude && name == "PreToolUse" && !hook::from_subagent(&raw) {
                hosted.own_tool_call(now, "hook:PreToolUse");
            }
            if agent == Agent::Claude && hosted.work_hook(&raw, now) {
                self.broadcast(&hosted.id);
            }
            self.refresh(&hosted);
        } else if agent == Agent::Claude && hosted.work_hook(&raw, now) {
            self.broadcast(&hosted.id);
        }
    }

    /// Whether a report from `conversation` is `hosted`'s own, recording a conversation it
    /// adopts and logging (ids only) one it ignores (fix-hook-session-match).
    pub(super) fn own_report(
        &self,
        hosted: &Hosted,
        conversation: &str,
        start: Option<&str>,
        now: u64,
    ) -> bool {
        match hosted.report_from(conversation, start) {
            Report::Own => true,
            Report::Adopted => {
                *lock(&hosted.conversation_known) = true;
                self.record_conversation(hosted.agent, &hosted.id, conversation);
                true
            }
            Report::Foreign if self.continued_in(hosted, conversation, now) => {
                hosted.continue_in(conversation);
                self.record_conversation(hosted.agent, &hosted.id, conversation);
                self.log
                    .line(&format!("conversation continued id={}", hosted.id));
                true
            }
            Report::Foreign => {
                if hosted.log_foreign_now(now) {
                    self.log
                        .line(&format!("hook from another conversation id={}", hosted.id));
                }
                false
            }
        }
    }

    /// Whether Claude Code carried `hosted`'s conversation on under `conversation`, read
    /// from the current conversation's transcript (fix-claude-conversations D1).
    fn continued_in(&self, hosted: &Hosted, conversation: &str, now: u64) -> bool {
        if hosted.agent != Agent::Claude || !hosted.check_continuation_now(now) {
            return false;
        }
        let (Some(current), Some(projects)) = (hosted.conversation_id(), claude_projects()) else {
            return false;
        };
        hq_signals::history::claude_continuation(&projects, &current).as_deref()
            == Some(conversation)
    }

    fn tick_loop(self: Arc<Self>) {
        let mut idle_since: Option<Instant> = None;
        loop {
            thread::sleep(TICK);
            let sessions: Vec<Arc<Hosted>> = lock(&self.live).values().cloned().collect();
            let now = now_ms();
            for hosted in &sessions {
                hosted.tick(now);
                // Background commands end when their processes do (add-background-work-status D6).
                let work_changed = hosted.prune_work(now);
                self.refresh(hosted);
                if work_changed {
                    self.broadcast(&hosted.id);
                }
            }
            // Remote control keeps the host up: a phone has no way to start it.
            if sessions.is_empty()
                && self.clients.load(Ordering::SeqCst) == 0
                && !self.remote.running()
            {
                let since = *idle_since.get_or_insert_with(Instant::now);
                if since.elapsed() >= self.idle_exit {
                    self.shutdown("idle");
                }
            } else {
                idle_since = None;
            }
        }
    }

    fn spawn_signal_handler(self: &Arc<Self>) {
        use signal_hook::consts::{SIGHUP, SIGINT, SIGTERM};
        let Ok(mut signals) = signal_hook::iterator::Signals::new([SIGHUP, SIGINT, SIGTERM]) else {
            self.log.line("signal handler unavailable");
            return;
        };
        let host = Arc::clone(self);
        thread::spawn(move || {
            for signal in signals.forever() {
                // A hangup of the terminal that started the host is not a reason to stop.
                if signal != SIGHUP {
                    host.shutdown("signal");
                }
            }
        });
    }

    /// Ends every hosted agent, records them inactive, and exits the process.
    fn shutdown(&self, reason: &str) -> ! {
        if self.stopping.swap(true, Ordering::SeqCst) {
            // Another thread is already shutting down and will exit the process.
            loop {
                thread::park();
            }
        }
        self.log.line(&format!("host stopping reason={reason}"));
        // New clients reach a fresh host instead of this one while agents wind down.
        let _ = std::fs::remove_file(&self.paths.control_socket);
        let _ = std::fs::remove_file(&self.paths.hook_socket);
        let sessions: Vec<Arc<Hosted>> = lock(&self.live)
            .values()
            .chain(lock(&self.shells).values())
            .cloned()
            .collect();
        // What runs now starts again with the next host (add-inactive-sessions D2).
        let running: Vec<String> = sessions
            .iter()
            .filter(|hosted| !hosted.shell && !hosted.closing())
            .map(|hosted| hosted.id.clone())
            .collect();
        if let Err(error) = lock(&self.store).mark_for_start(&running, now_ms()) {
            self.log.line(&format!("index update failed error={error}"));
        }
        for hosted in &sessions {
            hosted.kill();
        }
        let deadline = Instant::now() + STOP_GRACE;
        while !(lock(&self.live).is_empty() && lock(&self.shells).is_empty())
            && Instant::now() < deadline
        {
            thread::sleep(Duration::from_millis(50));
        }
        if let Err(error) = lock(&self.store).end_all_live(now_ms()) {
            self.log.line(&format!("index update failed error={error}"));
        }
        // Phones hear the host go at once instead of waiting out QUIC's idle timeout.
        self.stop_gateway();
        self.log.line("host stopped");
        std::process::exit(0);
    }
}

fn not_found(reference: &str) -> Box<Response> {
    fail(
        ErrorCode::NotFound,
        format!("no session matches `{reference}`"),
    )
}

fn canonical_folder(cwd: &str) -> OpResult<String> {
    let missing = || {
        fail(
            ErrorCode::FolderNotFound,
            format!("folder `{cwd}` does not exist"),
        )
    };
    let path = Path::new(cwd).canonicalize().map_err(|_| missing())?;
    if !path.is_dir() {
        return Err(missing());
    }
    Ok(path.to_string_lossy().into_owned())
}

/// A session as the client on `device` sees it: the device in use for it is named only to
/// the others, so a desktop or phone never shows itself as having the session elsewhere.
fn seen_from(mut session: SessionInfo, device: Option<&str>) -> SessionInfo {
    if device.is_some() && session.phone.as_deref() == device {
        session.phone = None;
    }
    session
}

/// Probes each unique non-empty session folder once so 5,000 sessions sharing a handful of
/// workspaces only issue one `stat` per distinct folder.
fn probe_unique_folders(rows: &[SessionRow]) -> HashMap<String, bool> {
    let mut probed = HashMap::new();
    for row in rows {
        if row.cwd.is_empty() || probed.contains_key(&row.cwd) {
            continue;
        }
        probed.insert(row.cwd.clone(), Path::new(&row.cwd).is_dir());
    }
    probed
}

/// Filters user-configured `[agents.<id>] extra_args` to drop flags reserved by Headquarter's
/// own session identity or hook injection, returning `(kept, skipped)`.
fn filter_extra_args(agent: Agent, args: &[String]) -> (Vec<String>, Vec<String>) {
    let value_flags: &[&str] = match agent {
        Agent::Claude => &["--settings", "--session-id", "--resume"],
        Agent::Agy => &["--conversation"],
        Agent::Codex => &[],
    };
    let mut kept = Vec::with_capacity(args.len());
    let mut skipped = Vec::new();
    let mut idx = 0;
    while idx < args.len() {
        let arg = &args[idx];
        if agent == Agent::Codex && idx == 0 && arg == "resume" {
            skipped.push(arg.clone());
            idx += 1;
            continue;
        }
        if let Some(&flag) = value_flags.iter().find(|&&flag| {
            arg == flag
                || arg
                    .strip_prefix(flag)
                    .is_some_and(|rest| rest.starts_with('='))
        }) {
            skipped.push(flag.to_owned());
            if arg == flag && args.get(idx + 1).is_some_and(|next| !next.starts_with('-')) {
                idx += 2;
            } else {
                idx += 1;
            }
            continue;
        }
        kept.push(arg.clone());
        idx += 1;
    }
    (kept, skipped)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filter_extra_args_drops_reserved_identity_flags_and_keeps_user_flags() {
        let args: Vec<String> = [
            "--settings",
            "/tmp/evil.json",
            "--model",
            "sonnet",
            "--session-id=abc",
            "--resume",
            "old",
            "--verbose",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();
        let (kept, skipped) = filter_extra_args(Agent::Claude, &args);
        assert_eq!(kept, vec!["--model", "sonnet", "--verbose"]);
        assert_eq!(skipped, vec!["--settings", "--session-id", "--resume"]);

        let codex_args: Vec<String> = ["resume", "--search", "--model", "o3"]
            .into_iter()
            .map(str::to_owned)
            .collect();
        let (kept, skipped) = filter_extra_args(Agent::Codex, &codex_args);
        assert_eq!(kept, vec!["--search", "--model", "o3"]);
        assert_eq!(skipped, vec!["resume"]);

        let agy_args: Vec<String> = ["--conversation", "c1", "--model", "pro"]
            .into_iter()
            .map(str::to_owned)
            .collect();
        let (kept, skipped) = filter_extra_args(Agent::Agy, &agy_args);
        assert_eq!(kept, vec!["--model", "pro"]);
        assert_eq!(skipped, vec!["--conversation"]);
    }
}
