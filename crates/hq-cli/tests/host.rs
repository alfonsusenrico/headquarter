//! End-to-end tests of the host and `hq` with stub agents. Each test gets its own
//! data folder, `HOME`, and a `PATH` holding only stub agents and system tools, so no
//! real agent runs and no owner file is read.

use std::collections::VecDeque;
use std::io::{BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use hq_protocol::{
    DeviceKind, ErrorCode, Footprint, Frame, Holder, PROTOCOL_VERSION, Request, Response,
    SessionInfo, read_frame, write_frame,
};
use hq_signals::event::Agent;
use hq_signals::forward::ForwardedPayload;
use hq_signals::status::Status;

const HQ: &str = env!("CARGO_BIN_EXE_hq");
const WAIT: Duration = Duration::from_secs(10);

/// Waits for the OSC 7501 permission prompt to be answered, then reports work and
/// completion, then waits for a second line.
const INTERACTIVE_STUB: &str = r#"printf 'stub-ready\n'
printf '\033]7501;state=blocked:kind=permission\007'
read line
printf 'got:%s\n' "$line"
printf '\033]7501;state=working\007'
sleep 0.3
printf '\033]7501;state=done\007'
read second
printf 'second:%s\n' "$second"
sleep 30
"#;

/// Records its arguments, one per line, then idles. Answers the host's outside-session
/// query (`claude agents --json`) with no sessions.
const RECORDING_STUB: &str = r#"if [ "$1" = "agents" ]; then echo '[]'; exit 0; fi
printf '%s\n' "$@" >> "$STUB_ARGS"
printf 'recording-stub\n'
sleep 30
"#;

struct TestEnv {
    root: PathBuf,
    daemons: Vec<Child>,
}

impl TestEnv {
    fn new(name: &str) -> TestEnv {
        let root = PathBuf::from(format!("/tmp/hqh-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for dir in ["data", "home", "stubs", "work"] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
        }
        TestEnv {
            root,
            daemons: Vec::new(),
        }
    }

    fn work(&self) -> PathBuf {
        self.root.join("work").canonicalize().unwrap()
    }

    fn host_dir(&self) -> PathBuf {
        self.root.join("data").join("headquarter")
    }

    fn stub(&self, agent: &str, script: &str) {
        let path = self.root.join("stubs").join(agent);
        std::fs::write(&path, format!("#!/bin/sh\n{script}")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn command(&self) -> Command {
        let mut command = Command::new(HQ);
        command
            .env("XDG_DATA_HOME", self.root.join("data"))
            .env("HOME", self.root.join("home"))
            .env(
                "PATH",
                format!("{}:/usr/bin:/bin", self.root.join("stubs").display()),
            )
            .env("STUB_ARGS", self.root.join("stub-args.txt"))
            // Stand-in agents report hooks through the host's own helper.
            .env("STUB_HQ", HQ)
            .env("XDG_CONFIG_HOME", self.root.join("config"))
            // Never run the owner's real login shell from tests.
            .env("SHELL", "/nonexistent/shell")
            // Nor an agent installed system-wide (Homebrew, /usr/local/bin).
            .env("HQ_SYSTEM_BIN_DIRS", "")
            // Remote control stays on this machine: direct addresses, no public relays.
            .env("HQ_REMOTE_RELAYS", "none")
            .env("HQ_IDLE_EXIT_SECS", "60")
            .env_remove("HQ_SESSION");
        command
    }

    fn hq(&self, args: &[&str]) -> Output {
        self.command()
            .args(args)
            .stdin(Stdio::null())
            .output()
            .unwrap()
    }

    fn start_daemon(&mut self) {
        self.spawn_daemon(&mut self.command());
    }

    fn spawn_daemon(&mut self, command: &mut Command) {
        let child = command
            .arg("daemon")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        self.daemons.push(child);
        let socket = self.host_dir().join("agentd.sock");
        wait_until("host socket", || UnixStream::connect(&socket).is_ok());
    }

    fn connect(&self) -> Conn {
        let mut conn = Conn::open(&self.host_dir().join("agentd.sock"));
        match conn.request(&Request::Hello {
            protocol: PROTOCOL_VERSION,
        }) {
            Response::Welcome { .. } => conn,
            other => panic!("unexpected greeting {other:?}"),
        }
    }

    /// Sessions in this test's index. The outside scan is machine-wide, so agents
    /// running elsewhere on the test machine show up as external entries; they are
    /// left out here and checked only through `all_sessions`.
    fn sessions(&self) -> Vec<SessionInfo> {
        self.all_sessions()
            .into_iter()
            .filter(|session| session.origin != hq_protocol::Origin::External)
            .collect()
    }

    fn all_sessions(&self) -> Vec<SessionInfo> {
        let mut client = self.connect();
        match client.request(&Request::List {}) {
            Response::Sessions { sessions, .. } => sessions,
            Response::SessionsChunk {
                mut sessions,
                mut done,
                ..
            } => {
                while !done {
                    match client.next_response() {
                        Response::SessionsChunk {
                            sessions: more,
                            done: chunk_done,
                            ..
                        } => {
                            sessions.extend(more);
                            done = chunk_done;
                        }
                        other => panic!("unexpected list chunk {other:?}"),
                    }
                }
                sessions
            }
            other => panic!("unexpected list answer {other:?}"),
        }
    }

    fn session(&self, id: &str) -> SessionInfo {
        self.sessions()
            .into_iter()
            .find(|session| session.id == id)
            .expect("session listed")
    }

    fn wait_status(&self, id: &str, status: Status) {
        wait_until(&format!("status {status:?}"), || {
            self.session(id).status == status
        });
    }

    fn create(&self, agent: Agent) -> SessionInfo {
        match self.connect().request(&Request::New {
            agent,
            cwd: self.work().to_string_lossy().into_owned(),
            args: vec![],
            term: None,
            name: None,
            group: None,
        }) {
            Response::Created { session } => session,
            other => panic!("unexpected create answer {other:?}"),
        }
    }

    fn log(&self) -> String {
        std::fs::read_to_string(self.host_dir().join("agentd.log")).unwrap_or_default()
    }
}

impl Drop for TestEnv {
    fn drop(&mut self) {
        if let Ok(stream) = UnixStream::connect(self.host_dir().join("agentd.sock")) {
            let mut conn = Conn::from_stream(stream);
            conn.send(&Request::Hello {
                protocol: PROTOCOL_VERSION,
            });
            conn.send(&Request::Stop {});
            let _ = conn.frames.recv_timeout(Duration::from_secs(2));
        }
        for daemon in &mut self.daemons {
            let _ = daemon.kill();
            let _ = daemon.wait();
        }
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// A client connection whose frames arrive on a channel, so reads can time out
/// without breaking framing.
struct Conn {
    writer: UnixStream,
    frames: Receiver<Frame>,
    /// `InUse` notices, set aside so they are never taken for an answer.
    in_use: VecDeque<Holder>,
    /// `LastDevice` updates, set aside so they are never taken for an answer.
    last_device: VecDeque<bool>,
}

impl Conn {
    fn open(socket: &Path) -> Conn {
        Conn::from_stream(UnixStream::connect(socket).unwrap())
    }

    fn from_stream(stream: UnixStream) -> Conn {
        let writer = stream.try_clone().unwrap();
        let (tx, frames) = mpsc::channel();
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stream);
            while let Ok(Some(frame)) = read_frame(&mut reader) {
                if tx.send(frame).is_err() {
                    return;
                }
            }
        });
        Conn {
            writer,
            frames,
            in_use: VecDeque::new(),
            last_device: VecDeque::new(),
        }
    }

    /// Ends the connection for the host now; dropping `Conn` alone leaves the socket
    /// open until its reader thread notices.
    fn close(self) {
        let _ = self.writer.shutdown(std::net::Shutdown::Both);
    }

    fn send(&mut self, request: &Request) {
        let _ = write_frame(&mut self.writer, &Frame::request(request));
    }

    fn send_frame(&mut self, frame: &Frame) {
        write_frame(&mut self.writer, frame).unwrap();
    }

    fn next_response(&mut self) -> Response {
        let deadline = Instant::now() + WAIT;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.frames.recv_timeout(left).expect("a response in time") {
                Frame::Control(bytes) => match Response::parse(&bytes).unwrap() {
                    Response::InUse { holder } => self.in_use.push_back(holder),
                    Response::LastDevice { here } => self.last_device.push_back(here),
                    response => return response,
                },
                _ => continue,
            }
        }
    }

    /// Waits for the host to say `expected` is in use, passing earlier notices.
    fn in_use_until(&mut self, expected: &Holder) {
        let deadline = Instant::now() + WAIT;
        loop {
            if let Some(at) = self.in_use.iter().position(|holder| holder == expected) {
                self.in_use.drain(..=at);
                return;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            match self.frames.recv_timeout(left) {
                Ok(Frame::Control(bytes)) => match Response::parse(&bytes) {
                    Ok(Response::InUse { holder }) => self.in_use.push_back(holder),
                    Ok(Response::LastDevice { here }) => self.last_device.push_back(here),
                    _ => {}
                },
                Ok(_) => {}
                Err(_) => panic!("{expected:?} not said to be in use; got {:?}", self.in_use),
            }
        }
    }

    /// Waits for the host to report `LastDevice { here: expected }`, passing earlier notices.
    fn last_device_until(&mut self, expected: bool) {
        let deadline = Instant::now() + WAIT;
        loop {
            if let Some(at) = self.last_device.iter().position(|here| *here == expected) {
                self.last_device.drain(..=at);
                return;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            match self.frames.recv_timeout(left) {
                Ok(Frame::Control(bytes)) => match Response::parse(&bytes) {
                    Ok(Response::LastDevice { here }) => self.last_device.push_back(here),
                    Ok(Response::InUse { holder }) => self.in_use.push_back(holder),
                    _ => {}
                },
                Ok(_) => {}
                Err(_) => panic!(
                    "last_device={expected} not received; got {:?}",
                    self.last_device
                ),
            }
        }
    }

    fn request(&mut self, request: &Request) -> Response {
        self.send(request);
        self.next_response()
    }

    /// Sends a request on a subscribed connection and returns its answer, past any
    /// changes the host sends first.
    fn answer(&mut self, request: &Request) -> Response {
        self.send(request);
        loop {
            match self.next_response() {
                Response::SessionChanged { .. }
                | Response::GroupsChanged { .. }
                | Response::DetailsChanged { .. }
                | Response::UsageChanged { .. }
                | Response::LastDevice { .. } => continue,
                other => return other,
            }
        }
    }

    /// Collects output until it contains `needle`; returns everything read.
    fn output_until(&mut self, needle: &str) -> String {
        let deadline = Instant::now() + WAIT;
        let mut seen = String::new();
        while !seen.contains(needle) {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.frames.recv_timeout(left) {
                Ok(Frame::Output(bytes)) => seen.push_str(&String::from_utf8_lossy(&bytes)),
                Ok(Frame::Control(bytes)) => {
                    if let Ok(Response::InUse { holder }) = Response::parse(&bytes) {
                        self.in_use.push_back(holder);
                    }
                }
                Ok(_) => {}
                Err(_) => panic!("`{needle}` not seen; got {seen:?}"),
            }
        }
        seen
    }

    /// All output that arrives within `wait`.
    fn output_for(&mut self, wait: Duration) -> String {
        let deadline = Instant::now() + wait;
        let mut seen = String::new();
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.frames.recv_timeout(left) {
                Ok(Frame::Output(bytes)) => seen.push_str(&String::from_utf8_lossy(&bytes)),
                Ok(_) => {}
                Err(_) => return seen,
            }
        }
    }
}

fn wait_until(what: &str, mut condition: impl FnMut() -> bool) {
    let deadline = Instant::now() + WAIT;
    while !condition() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn mode(path: &Path) -> u32 {
    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[test]
fn single_instance_with_private_files() {
    let mut env = TestEnv::new("single");
    env.start_daemon();
    let second = env.hq(&["daemon"]);
    assert!(!second.status.success());
    assert!(String::from_utf8_lossy(&second.stderr).contains("already running"));
    assert!(env.sessions().is_empty(), "first host still serves");

    assert_eq!(mode(&env.host_dir()), 0o700);
    assert_eq!(mode(&env.host_dir().join("agentd.sock")), 0o600);
    assert_eq!(mode(&env.host_dir().join("hooks.sock")), 0o600);
}

#[test]
fn a_new_host_waits_for_a_stopping_one() {
    let env = TestEnv::new("stopping");
    std::fs::create_dir_all(env.host_dir()).unwrap();
    // A stopping host: its socket is gone, its lock still held while agents end.
    let held = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(env.host_dir().join("agentd.lock"))
        .unwrap();
    held.lock().unwrap();
    let mut waiting = env
        .command()
        .arg("daemon")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    std::thread::sleep(Duration::from_millis(800));
    assert!(
        waiting.try_wait().unwrap().is_none(),
        "it waits instead of giving up"
    );
    held.unlock().unwrap();
    let socket = env.host_dir().join("agentd.sock");
    wait_until("the new host serves", || {
        UnixStream::connect(&socket).is_ok()
    });
    assert!(env.sessions().is_empty());
    let mut env = env;
    env.daemons.push(waiting);
}

/// agy 1.4.7's reports around a turn that leaves an artifact to review, then a real wait
/// (fix-agy-artifact-review).
const AGY_REVIEW_STUB: &str = r#"printf 'stub-ready\n'
read line
printf '\033]7501;state=working:app=antigravity\007'
sleep 0.3
printf '\033]7501;state=blocked:kind=permission:app=antigravity:msg=QXBwcm92ZSBwbGFu\007'
printf 'artifact-ready\n'
read second
printf '\033]7501;state=blocked:kind=permission:app=antigravity:msg=VHJ1c3QgdGhpcyBmb2xkZXI/\007'
sleep 30
"#;

#[test]
fn an_agy_artifact_review_is_a_finished_turn_not_a_wait() {
    let mut env = TestEnv::new("agyreview");
    env.stub("agy", AGY_REVIEW_STUB);
    env.start_daemon();
    let session = env.create(Agent::Agy);
    let mut client = env.connect();
    assert!(matches!(
        client.request(&Request::Attach {
            session: session.id.clone(),
            cols: 100,
            rows: 30
        }),
        Response::Attached { .. }
    ));
    client.output_until("stub-ready");
    client.send_frame(&Frame::Input(b"plan it\n".to_vec()));
    client.output_until("artifact-ready");
    env.wait_status(&session.id, Status::DoneUnread);
    // A real approval still needs the owner.
    client.send_frame(&Frame::Input(b"next\n".to_vec()));
    env.wait_status(&session.id, Status::NeedsYou);
}

/// Codex 0.180.0 asking whether to trust its folder, beside its chat's own status
/// (fix-engine-status-and-usage-reads).
const CODEX_TRUST_STUB: &str = r#"printf '\033]7501;state=blocked:app=codex:kind=permission:id=startup/trust\033\\'
printf 'Trust this folder?\n'
read answer
printf '\033]7501;state=clear:id=startup/trust\033\\'
printf '\033]7501;state=idle:app=codex\033\\'
sleep 30
"#;

#[test]
fn a_codex_startup_question_needs_the_owner_until_answered() {
    let mut env = TestEnv::new("codextrust");
    env.stub("codex", CODEX_TRUST_STUB);
    env.start_daemon();
    let session = env.create(Agent::Codex);
    env.wait_status(&session.id, Status::NeedsYou);
    assert_eq!(
        env.session(&session.id).needs_reason,
        Some(hq_signals::event::NeedsReason::Permission)
    );
    let mut client = env.connect();
    assert!(matches!(
        client.request(&Request::Attach {
            session: session.id.clone(),
            cols: 100,
            rows: 30
        }),
        Response::Attached { .. }
    ));
    client.output_until("Trust this folder?");
    client.send_frame(&Frame::Input(b"yes\n".to_vec()));
    env.wait_status(&session.id, Status::Done);
}

#[test]
fn hosted_session_survives_detach_and_reports_status() {
    let mut env = TestEnv::new("attach");
    env.stub("agy", INTERACTIVE_STUB);
    env.start_daemon();
    let session = env.create(Agent::Agy);
    assert!(session.live);
    assert_eq!(session.name, "agy-1");
    env.wait_status(&session.id, Status::NeedsYou);

    let mut first = env.connect();
    assert!(matches!(
        first.request(&Request::Attach {
            session: session.id.clone(),
            cols: 100,
            rows: 30
        }),
        Response::Attached { .. }
    ));
    first.output_until("stub-ready");
    first.send_frame(&Frame::Input(b"yes\n".to_vec()));
    first.output_until("got:yes");
    env.wait_status(&session.id, Status::DoneUnread);
    assert!(matches!(
        first.request(&Request::Detach {}),
        Response::Detached
    ));
    drop(first);

    // The agent kept running; a new client catches up on earlier output.
    let mut second = env.connect();
    assert!(matches!(
        second.request(&Request::Attach {
            session: "agy-1".into(),
            cols: 80,
            rows: 24
        }),
        Response::Attached { .. }
    ));
    second.output_until("got:yes");
    second.send_frame(&Frame::Input(b"two\n".to_vec()));
    second.output_until("second:two");

    assert!(matches!(
        env.connect().request(&Request::Kill {
            session: session.id.clone()
        }),
        Response::Done
    ));
    let ended = loop {
        match second.next_response() {
            Response::Ended { session: id, .. } => break id,
            _ => continue,
        }
    };
    assert_eq!(ended, session.id);
    env.wait_status(&session.id, Status::Inactive);
    assert!(!env.session(&session.id).live);
}

/// Switches modes as a full-screen agent does at startup (alternate screen, mouse drags
/// in SGR, bracketed paste; focus reports on and off again; a synchronized update left
/// open), then prints more than the catch-up keeps.
const FULL_SCREEN_STUB: &str = r#"printf '\033[?1049h\033[?1002h\033[?1006h\033[?2004h\033[?1004h\033[?1004l\033[?2026h'
head -c 1300000 /dev/zero | tr '\0' 'x'
printf '\033[?2026l\nfiller-done\n'
sleep 30
"#;

/// The modes a terminal fed `bytes` ends in, as the app's terminal model reads them.
fn modes_after(bytes: &[u8]) -> alacritty_terminal::term::TermMode {
    use alacritty_terminal::event::VoidListener;
    use alacritty_terminal::term::{Config, Term, test::TermSize};
    use alacritty_terminal::vte::ansi::{Processor, StdSyncHandler};
    let mut term = Term::new(Config::default(), &TermSize::new(80, 24), VoidListener);
    let mut parser: Processor<StdSyncHandler> = Processor::new();
    parser.advance(&mut term, bytes);
    *term.mode()
}

#[test]
fn a_late_viewer_of_a_full_screen_agent_gets_its_modes_not_its_old_frames() {
    use alacritty_terminal::term::TermMode;
    let mut env = TestEnv::new("modes");
    env.stub("agy", FULL_SCREEN_STUB);
    env.start_daemon();
    let session = env.create(Agent::Agy);
    let mut first = env.connect();
    first.request(&Request::Attach {
        session: session.id.clone(),
        cols: 80,
        rows: 24,
    });
    first.output_until("filler-done");

    let mut late = env.connect();
    assert!(matches!(
        late.request(&Request::Attach {
            session: session.id.clone(),
            cols: 80,
            rows: 24
        }),
        Response::Attached { .. }
    ));
    let replay = late.output_for(Duration::from_secs(1));
    assert!(
        !replay.contains("filler-done") && !replay.contains("xxxx"),
        "no old frames (fix-phone-scroll-link D6): {} bytes",
        replay.len()
    );
    let modes = modes_after(replay.as_bytes());
    for (mode, name) in [
        (TermMode::ALT_SCREEN, "alternate screen"),
        (TermMode::MOUSE_DRAG, "mouse drags"),
        (TermMode::SGR_MOUSE, "SGR mouse"),
        (TermMode::BRACKETED_PASTE, "bracketed paste"),
    ] {
        assert!(modes.contains(mode), "{name} lost");
    }
    assert!(
        !modes.contains(TermMode::FOCUS_IN_OUT),
        "a mode switched off again stays off"
    );
}

/// An agent that prints inline and stays on the main screen.
const INLINE_STUB: &str = r#"printf 'inline-1\ninline-2\ninline-done\n'
sleep 30
"#;

#[test]
fn a_late_viewer_of_an_inline_agent_gets_its_output_again() {
    let mut env = TestEnv::new("inline");
    env.stub("agy", INLINE_STUB);
    env.start_daemon();
    let session = env.create(Agent::Agy);
    let mut first = env.connect();
    first.request(&Request::Attach {
        session: session.id.clone(),
        cols: 80,
        rows: 24,
    });
    first.output_until("inline-done");
    let mut late = env.connect();
    late.request(&Request::Attach {
        session: session.id.clone(),
        cols: 80,
        rows: 24,
    });
    let replay = late.output_until("inline-done");
    assert!(replay.contains("inline-1"), "the history comes again");
}

/// A Claude Code stand-in that reports a background Bash call through the hooks, as
/// Claude Code 2.1.312 does, starting a process during the call; the process ends when
/// `$STUB_ARGS.stop` appears.
const CLAUDE_BACKGROUND_COMMAND_STUB: &str = r#"session=""
while [ $# -gt 0 ]; do [ "$1" = "--session-id" ] && session="$2"; shift; done
hook() { "$STUB_HQ" hook-forward --socket "$XDG_DATA_HOME/headquarter/hooks.sock" --agent claude "$1"; }
call='"tool_name":"Bash","tool_use_id":"t1","tool_input":{"command":"sleep","run_in_background":true}'
printf 'stub-ready\n'
while [ ! -e "$STUB_ARGS.go" ]; do sleep 0.1; done
hook "{\"hook_event_name\":\"PreToolUse\",\"session_id\":\"$session\",$call}"
sleep 60 &
background=$!
sleep 0.3
hook "{\"hook_event_name\":\"PostToolUse\",\"session_id\":\"$session\",$call}"
while [ ! -e "$STUB_ARGS.stop" ]; do sleep 0.1; done
kill $background
sleep 60
"#;

#[test]
fn a_background_command_counts_while_its_process_runs() {
    let mut env = TestEnv::new("bgcommand");
    env.stub("claude", CLAUDE_BACKGROUND_COMMAND_STUB);
    env.start_daemon();
    let session = env.create(Agent::Claude);
    assert!(env.session(&session.id).background.is_empty());
    std::fs::write(env.root.join("stub-args.txt.go"), "").unwrap();
    wait_until("the command counted", || {
        env.session(&session.id).background.commands == 1
    });
    std::fs::write(env.root.join("stub-args.txt.stop"), "").unwrap();
    wait_until("the command gone", || {
        env.session(&session.id).background.is_empty()
    });
}

/// A Claude Code stand-in that reports a background agent as a child record, as Claude
/// Code 2.1.312 does, then clears it when `$STUB_ARGS.stop` appears.
const CLAUDE_BACKGROUND_AGENT_STUB: &str = r#"printf 'stub-ready\n'
while [ ! -e "$STUB_ARGS.go" ]; do sleep 0.1; done
printf '\033]7501;state=working:app=claude-code:id=a8d59:title=QmFja2dyb3VuZCBzbGVlcCB0YXNr\007'
printf '\033]7501;state=done:app=claude-code\007'
while [ ! -e "$STUB_ARGS.stop" ]; do sleep 0.1; done
printf '\033]7501;state=clear:id=a8d59\007'
sleep 60
"#;

#[test]
fn a_background_agent_counts_with_its_title_until_cleared() {
    let mut env = TestEnv::new("bgagent");
    env.stub("claude", CLAUDE_BACKGROUND_AGENT_STUB);
    env.start_daemon();
    let session = env.create(Agent::Claude);
    std::fs::write(env.root.join("stub-args.txt.go"), "").unwrap();
    wait_until("the agent counted", || {
        env.session(&session.id).background.agents == 1
    });
    assert_eq!(
        env.session(&session.id).background.agent_title.as_deref(),
        Some("Background sleep task")
    );
    std::fs::write(env.root.join("stub-args.txt.stop"), "").unwrap();
    wait_until("the agent cleared", || {
        env.session(&session.id).background.is_empty()
    });
    // The title is display-only: never in the host's log.
    assert!(!env.log().contains("Background sleep task"));
}

/// A Claude Code stand-in for a turn that leaves a command running, with the hooks and
/// reports Claude Code 2.1.358 sends, in their order: it says it works again right after the
/// turn ended, and gives the command a record of its own. `$STUB_ARGS.end` ends the command
/// and wakes it, `$STUB_ARGS.reply` ends that turn.
const CLAUDE_COMMAND_LEFT_STUB: &str = r#"session=""
while [ $# -gt 0 ]; do [ "$1" = "--session-id" ] && session="$2"; shift; done
hook() {
  "$STUB_HQ" hook-forward --socket "$XDG_DATA_HOME/headquarter/hooks.sock" --agent claude \
    "{\"session_id\":\"$session\",\"hook_event_name\":$1}"
  sleep 0.1
}
report() { printf '\033]7501;state=%s\007' "$1"; }
call='"tool_name":"Bash","tool_use_id":"t1","tool_input":{"command":"sleep","run_in_background":true}'
printf 'stub-ready\n'
while [ ! -e "$STUB_ARGS.go" ]; do sleep 0.1; done
report "working:app=claude-code"
hook '"UserPromptSubmit"'
hook "\"PreToolUse\",$call"
sleep 60 &
background=$!
report "working:app=claude-code:id=bj5av5j4d:title=QmFja2dyb3VuZCBzbGVlcCB0YXNr"
hook "\"PostToolUse\",$call,\"tool_response\":{\"backgroundTaskId\":\"bj5av5j4d\"}"
hook '"Stop"'
report "working:app=claude-code:msg=MSBzaGVsbCBzdGlsbCBydW5uaW5n"
hook '"PreToolUse","agent_id":"a1","tool_name":"Read","tool_use_id":"t2"'
printf 'stub-waits\n'
while [ ! -e "$STUB_ARGS.end" ]; do sleep 0.1; done
kill $background
report "working:app=claude-code"
report "clear:id=bj5av5j4d"
hook '"UserPromptSubmit"'
while [ ! -e "$STUB_ARGS.reply" ]; do sleep 0.1; done
hook '"Stop"'
report "done:app=claude-code"
sleep 60
"#;

#[test]
fn a_claude_turn_that_left_a_command_running_is_over() {
    let mut env = TestEnv::new("bgturn");
    env.stub("claude", CLAUDE_COMMAND_LEFT_STUB);
    env.start_daemon();
    let session = env.create(Agent::Claude);
    let mut attached = env.connect();
    attached.request(&Request::Attach {
        session: session.id.clone(),
        cols: 80,
        rows: 24,
    });
    let signal = |name: &str| {
        std::fs::write(env.root.join(format!("stub-args.txt.{name}")), "").unwrap();
    };
    signal("go");
    attached.output_until("stub-waits");
    // Every report is in by now; a few of the host's own checks must not change it.
    std::thread::sleep(Duration::from_millis(1_200));
    let waiting = env.session(&session.id);
    assert_eq!(waiting.status, Status::DoneUnread, "{}", env.log());
    assert_eq!(
        (waiting.background.commands, waiting.background.agents),
        (1, 0)
    );
    assert_eq!(waiting.background.agent_title, None);
    signal("end");
    wait_until("the turn about it", || {
        let woken = env.session(&session.id);
        woken.status == Status::Working && woken.background.is_empty()
    });
    signal("reply");
    wait_until("the reply", || {
        env.session(&session.id).status == Status::DoneUnread
    });
    let log = env.log();
    assert!(!log.contains("bj5av5j4d") && !log.contains("Background sleep task"));
}

/// Claude Code compacts its context in the middle of a turn, which then ends without another
/// tool call; later the owner runs `/compact`. Reports as observed with Claude Code 2.1.358
/// (`research/evidence/idle-after-compaction/`).
const CLAUDE_COMPACTION_STUB: &str = r#"session=""
while [ $# -gt 0 ]; do [ "$1" = "--session-id" ] && session="$2"; shift; done
hook() {
  "$STUB_HQ" hook-forward --socket "$XDG_DATA_HOME/headquarter/hooks.sock" --agent claude \
    "{\"session_id\":\"$session\",\"hook_event_name\":$1}"
  sleep 0.1
}
report() { printf '\033]7501;state=%s\007' "$1"; }
step() { while [ ! -e "$STUB_ARGS.$1" ]; do sleep 0.1; done; }
printf 'stub-ready\n'
step go
report "working:app=claude-code"
hook '"UserPromptSubmit"'
session="11111111-2222-4333-8444-555555555555"
hook '"SessionStart","source":"compact"'
printf 'stub-compacted\n'
step reply
hook '"Stop"'
report "done:app=claude-code"
step compact
report "working:app=claude-code"
hook '"SessionStart","source":"compact"'
printf 'stub-compacted-again\n'
step finish
report "done:app=claude-code"
sleep 60
"#;

#[test]
fn a_compaction_does_not_end_a_claude_turn() {
    let mut env = TestEnv::new("compact");
    env.stub("claude", CLAUDE_COMPACTION_STUB);
    env.start_daemon();
    let session = env.create(Agent::Claude);
    let mut attached = env.connect();
    attached.request(&Request::Attach {
        session: session.id.clone(),
        cols: 80,
        rows: 24,
    });
    let signal = |name: &str| {
        std::fs::write(env.root.join(format!("stub-args.txt.{name}")), "").unwrap();
    };
    let status = || env.session(&session.id).status;
    signal("go");
    attached.output_until("stub-compacted");
    assert_eq!(status(), Status::Working, "{}", env.log());
    // The end comes from the conversation the compaction continued in.
    signal("reply");
    wait_until("the reply", || status() == Status::DoneUnread);

    signal("compact");
    attached.output_until("stub-compacted-again");
    assert_eq!(status(), Status::Working, "{}", env.log());
    signal("finish");
    wait_until("the end of /compact", || status() == Status::DoneUnread);
}

/// Keeps Claude Code's session record for itself, with the status in
/// `$STUB_ARGS.state`, and counts how often `claude agents` is started.
const CLAUDE_RECORD_STUB: &str = r#"if [ "$1" = "agents" ]; then
  echo run >> "$STUB_ARGS.agents"
  echo '[]'
  exit 0
fi
records="$HOME/.claude/sessions"
printf 'stub-ready\n'
while :; do
  printf '{"pid":%s,"cwd":"/w","kind":"interactive","sessionId":"s","startedAt":1,"status":"%s"}' $$ "$(cat "$STUB_ARGS.state")" > "$records/$$.tmp"
  mv "$records/$$.tmp" "$records/$$.json"
  sleep 0.2
done
"#;

#[test]
fn claude_records_spare_starting_claude_each_scan() {
    let mut env = TestEnv::new("records");
    env.stub("claude", CLAUDE_RECORD_STUB);
    let state = env.root.join("stub-args.txt.state");
    std::fs::write(&state, "idle").unwrap();
    std::fs::create_dir_all(env.root.join("home/.claude/sessions")).unwrap();
    env.start_daemon();
    let session = env.create(Agent::Claude);
    env.wait_status(&session.id, Status::Done);
    // A hosted session's record saying busy or "shell" after its turn is background work
    // shown beside the status, never working (add-background-work-status D4).
    std::fs::write(&state, "shell").unwrap();
    std::thread::sleep(Duration::from_secs(3));
    assert_eq!(env.session(&session.id).status, Status::Done);

    let runs = std::fs::read_to_string(env.root.join("stub-args.txt.agents"))
        .unwrap_or_default()
        .lines()
        .count();
    assert!(runs <= 1, "claude agents started {runs} times");
}

/// Counts `claude agents` runs, which the host starts on every outside scan while
/// Claude Code keeps no session records.
const CLAUDE_SCAN_COUNTER: &str = r#"if [ "$1" = "agents" ]; then
  echo run >> "$STUB_ARGS.agents"
  echo '[]'
  exit 0
fi
sleep 30
"#;

#[test]
fn the_outside_scan_slows_while_nobody_looks() {
    let mut env = TestEnv::new("pace");
    env.stub("claude", CLAUDE_SCAN_COUNTER);
    env.start_daemon();
    let runs = env.root.join("stub-args.txt.agents");
    let scans = || {
        std::fs::read_to_string(&runs)
            .unwrap_or_default()
            .lines()
            .count()
    };
    wait_until("first scan", || scans() >= 1);
    std::thread::sleep(Duration::from_secs(7));
    assert_eq!(scans(), 1, "scanned while no client was connected");

    let mut app = env.connect();
    assert!(matches!(
        app.request(&Request::Subscribe { usage: false }),
        Response::Done
    ));
    wait_until("a scan as the client subscribes", || scans() >= 2);
    wait_until("the next scan 5 s later", || scans() >= 3);

    assert!(matches!(
        app.answer(&Request::Visible { visible: false }),
        Response::Done
    ));
    std::thread::sleep(Duration::from_secs(1));
    let hidden = scans();
    std::thread::sleep(Duration::from_secs(7));
    assert_eq!(scans(), hidden, "scanned while the window was hidden");

    assert!(env.hq(&["ls"]).status.success());
    wait_until("a scan after listing", || scans() > hidden);
}

/// Prints the terminal size whenever it changes.
const SIZE_STUB: &str = r#"trap 'printf "size:%s\n" "$(stty size)"' WINCH
printf 'stub-ready\n'
while :; do sleep 0.1; done
"#;

/// The same, on the alternate screen as full-screen agents are.
const FULL_SCREEN_SIZE_STUB: &str = r#"trap 'printf "size:%s\n" "$(stty size)"' WINCH
printf '\033[?1049h'
: > "$STUB_ARGS.ready"
while :; do sleep 0.1; done
"#;

#[test]
fn a_viewer_leaving_returns_the_session_to_the_size_still_shown() {
    let mut env = TestEnv::new("size");
    env.stub("agy", SIZE_STUB);
    env.start_daemon();
    let session = env.create(Agent::Agy);
    let attach = |conn: &mut Conn, cols, rows| {
        assert!(matches!(
            conn.request(&Request::Attach {
                session: session.id.clone(),
                cols,
                rows
            }),
            Response::Attached { .. }
        ));
    };
    let mut app = env.connect();
    attach(&mut app, 100, 30);
    app.output_until("stub-ready");
    app.send(&Request::Resize {
        cols: 120,
        rows: 50,
    });
    app.output_until("size:50 120");
    let mut terminal = env.connect();
    attach(&mut terminal, 110, 40);
    app.output_until("size:40 110");
    assert!(matches!(
        terminal.request(&Request::Detach {}),
        Response::Detached
    ));
    app.output_until("size:50 120");
}

/// Waits until the full-screen stub agent handles size changes, then attaches once and lets
/// that attach's redraw end, so a test measures only its own attaches. The stub says so in
/// `$STUB_ARGS.ready`: a viewer gets no text a full-screen agent printed before it attached.
fn wait_for_stub(env: &TestEnv, session: &str, cols: u16, rows: u16) {
    let ready = env.root.join("stub-args.txt.ready");
    wait_until("the stub agent", || ready.exists());
    let mut warm = env.connect();
    assert!(matches!(
        warm.request(&Request::Attach {
            session: session.to_owned(),
            cols,
            rows
        }),
        Response::Attached { .. }
    ));
    std::thread::sleep(Duration::from_millis(700));
}

/// Repaints on every size change it handles, erasing the screen first as full-screen
/// agents do, and notes each size it handled in `$STUB_ARGS.sizes`. It handles signals only between 0.1 s sleeps, like a busy agent, so two size
/// changes in the same instant reach it as one.
const REPAINT_STUB: &str = r#"trap 'size=$(stty size); echo "$size" >> "$STUB_ARGS.sizes"; printf "\033[2J"' WINCH
printf '\033[?1049h'
: > "$STUB_ARGS.ready"
while :; do sleep 0.1; done
"#;

/// Attaching asks the agent to repaint even at the size it already has: one row fewer,
/// then the size again once it has repainted (fix-reattach-redraw).
#[test]
fn attaching_at_the_agents_own_size_still_makes_it_repaint() {
    let mut env = TestEnv::new("repaint");
    env.stub("agy", REPAINT_STUB);
    env.start_daemon();
    let session = env.create(Agent::Agy);
    wait_for_stub(&env, &session.id, 100, 30);
    let sizes = env.root.join("stub-args.txt.sizes");
    for _ in 0..2 {
        std::fs::write(&sizes, "").unwrap();
        let mut app = env.connect();
        assert!(matches!(
            app.request(&Request::Attach {
                session: session.id.clone(),
                cols: 100,
                rows: 30
            }),
            Response::Attached { .. }
        ));
        wait_until("two repaints", || {
            std::fs::read_to_string(&sizes).is_ok_and(|seen| seen.lines().count() >= 2)
        });
        assert_eq!(
            std::fs::read_to_string(&sizes).unwrap(),
            "29 100\n30 100\n",
            "one row fewer, then its own size, each handled on its own"
        );
    }
}

/// A full-screen agent that never erases its screen gets its size back after half a second.
#[test]
fn a_silent_agent_gets_its_size_back_after_a_redraw() {
    let mut env = TestEnv::new("silent");
    env.stub("agy", FULL_SCREEN_SIZE_STUB);
    env.start_daemon();
    let session = env.create(Agent::Agy);
    wait_for_stub(&env, &session.id, 90, 20);
    let mut app = env.connect();
    assert!(matches!(
        app.request(&Request::Attach {
            session: session.id.clone(),
            cols: 90,
            rows: 20
        }),
        Response::Attached { .. }
    ));
    let started = Instant::now();
    app.output_until("size:19 90");
    app.output_until("size:20 90");
    assert!(
        started.elapsed() >= Duration::from_millis(400),
        "restored after the wait"
    );
}

/// A newer size replaces a redraw still waiting, so the agent ends at the latest viewer's
/// size.
#[test]
fn quick_attaches_end_at_the_latest_size() {
    let mut env = TestEnv::new("quick");
    env.stub("agy", FULL_SCREEN_SIZE_STUB);
    env.start_daemon();
    let session = env.create(Agent::Agy);
    wait_for_stub(&env, &session.id, 80, 24);
    let attach = |conn: &mut Conn, cols, rows| {
        assert!(matches!(
            conn.request(&Request::Attach {
                session: session.id.clone(),
                cols,
                rows
            }),
            Response::Attached { .. }
        ));
    };
    let mut first = env.connect();
    let mut second = env.connect();
    attach(&mut first, 100, 30);
    attach(&mut second, 120, 40);
    second.output_until("size:40 120");
    std::thread::sleep(Duration::from_millis(800));
    let mut later = String::new();
    while let Ok(frame) = second.frames.try_recv() {
        if let Frame::Output(bytes) = frame {
            later.push_str(&String::from_utf8_lossy(&bytes));
        }
    }
    assert!(
        !later.contains("size:30 100"),
        "an older redraw came back: {later:?}"
    );
}

#[test]
fn hooks_route_to_their_own_session_and_stay_out_of_the_log() {
    let mut env = TestEnv::new("hooks");
    env.stub("claude", RECORDING_STUB);
    env.start_daemon();
    let first = env.create(Agent::Claude);
    let second = env.create(Agent::Claude);
    assert_eq!(first.agent_session_id.as_deref(), Some(first.id.as_str()));

    let payload = ForwardedPayload {
        ancestors: None,
        agent: "claude".into(),
        raw: format!(
            r#"{{"session_id":"{}","hook_event_name":"UserPromptSubmit","prompt":"SECRET-HOOK-TEXT"}}"#,
            first.id
        ),
        session: Some(first.id.clone()),
    };
    let mut hooks = UnixStream::connect(env.host_dir().join("hooks.sock")).unwrap();
    writeln!(hooks, "{}", serde_json::to_string(&payload).unwrap()).unwrap();
    drop(hooks);

    env.wait_status(&first.id, Status::Working);
    assert_eq!(env.session(&second.id).status, Status::Done);

    let log = env.log();
    assert!(log.contains("session started"));
    let expected = format!(
        "status session={} from=Done to=Working source=hook:UserPromptSubmit",
        first.id
    );
    assert_eq!(
        log.lines().filter(|line| line.ends_with(&expected)).count(),
        1
    );
    assert!(!log.contains("SECRET-HOOK-TEXT"));
    assert!(!log.contains("recording-stub"));
}

#[test]
fn a_claude_copy_cannot_report_for_a_live_hosted_conversation() {
    let mut env = TestEnv::new("copy");
    env.stub("claude", RECORDING_STUB);
    env.start_daemon();
    let session = env.create(Agent::Claude);
    let payload = format!(
        r#"{{"session_id":"{}","hook_event_name":"UserPromptSubmit"}}"#,
        session.id
    );
    let result = env
        .command()
        .env("HQ_SESSION", &session.id)
        .args(["hook-forward", "--agent", "claude", "--socket"])
        .arg(env.host_dir().join("hooks.sock"))
        .arg(payload)
        .status()
        .unwrap();
    assert!(result.success());
    wait_until("foreign hook processed", || {
        env.session(&session.id).status == Status::Working
            || env.log().contains("hook from another conversation")
    });
    assert_eq!(env.session(&session.id).status, Status::Done);
}

/// Sends a hook event as the forwarder of the agent launched for `session` would, from
/// Claude Code `conversation`. Each hook is its own connection, served on its own thread,
/// so events are spaced as an agent's are to arrive in order.
fn send_hook(env: &TestEnv, session: &str, conversation: &str, fields: &str) {
    let payload = ForwardedPayload {
        ancestors: None,
        agent: "claude".into(),
        raw: format!(r#"{{"session_id":"{conversation}",{fields}}}"#),
        session: Some(session.to_owned()),
    };
    let mut hooks = UnixStream::connect(env.host_dir().join("hooks.sock")).unwrap();
    writeln!(hooks, "{}", serde_json::to_string(&payload).unwrap()).unwrap();
    drop(hooks);
    std::thread::sleep(Duration::from_millis(100));
}

/// Claude Code's own daemon runs other conversations with the launch environment of the
/// session that started it, so they report under that session (fix-hook-session-match).
#[test]
fn a_report_from_another_claude_conversation_leaves_the_session_alone() {
    let mut env = TestEnv::new("foreign");
    env.stub("claude", RECORDING_STUB);
    env.start_daemon();
    let session = env.create(Agent::Claude);
    let own = session.id.clone();
    send_hook(
        &env,
        &own,
        &own,
        r#""hook_event_name":"SessionStart","source":"startup""#,
    );
    send_hook(&env, &own, &own, r#""hook_event_name":"UserPromptSubmit""#);
    env.wait_status(&own, Status::Working);

    send_hook(
        &env,
        &own,
        "daemon-conversation",
        r#""hook_event_name":"SessionStart","source":"startup""#,
    );
    send_hook(
        &env,
        &own,
        "daemon-conversation",
        r#""hook_event_name":"Notification","notification_type":"permission_prompt""#,
    );
    std::thread::sleep(Duration::from_millis(700));
    assert_eq!(env.session(&own).status, Status::Working);
    assert_eq!(
        env.log().matches("hook from another conversation").count(),
        1,
        "logged once a minute"
    );

    let mut follower = env.connect();
    assert!(matches!(
        follower.request(&Request::Subscribe { usage: false }),
        Response::Done
    ));
    follower.send(&Request::FollowDetails {
        session: Some(own.clone()),
    });
    for (conversation, model) in [
        ("daemon-conversation", "FOREIGN-MODEL"),
        (own.as_str(), "OWN-MODEL"),
    ] {
        let payload = ForwardedPayload {
            ancestors: None,
            agent: "details".into(),
            raw: format!(r#"{{"model":"{model}","session_id":"{conversation}"}}"#),
            session: Some(own.clone()),
        };
        let mut hooks = UnixStream::connect(env.host_dir().join("hooks.sock")).unwrap();
        writeln!(hooks, "{}", serde_json::to_string(&payload).unwrap()).unwrap();
    }
    let reported = loop {
        match follower.next_response() {
            Response::DetailsChanged { details, .. } if details.model.is_some() => break details,
            _ => continue,
        }
    };
    assert_eq!(reported.model.as_deref(), Some("OWN-MODEL"));

    send_hook(
        &env,
        &own,
        &own,
        r#""hook_event_name":"PermissionRequest","tool_name":"Bash""#,
    );
    env.wait_status(&own, Status::NeedsYou);
}

/// A resume can give the conversation a new id, and `/clear` starts a new one in place; the
/// session follows its agent's own starts.
#[test]
fn a_claude_session_follows_the_conversation_its_agent_starts() {
    let mut env = TestEnv::new("follows");
    env.stub("claude", RECORDING_STUB);
    env.start_daemon();
    let session = env.create(Agent::Claude);
    let id = session.id.clone();

    send_hook(
        &env,
        &id,
        "resumed-as",
        r#""hook_event_name":"SessionStart","source":"resume""#,
    );
    send_hook(
        &env,
        &id,
        "resumed-as",
        r#""hook_event_name":"UserPromptSubmit""#,
    );
    env.wait_status(&id, Status::Working);
    assert_eq!(
        env.session(&id).agent_session_id.as_deref(),
        Some("resumed-as")
    );

    send_hook(
        &env,
        &id,
        "cleared-to",
        r#""hook_event_name":"SessionStart","source":"clear""#,
    );
    send_hook(
        &env,
        &id,
        "cleared-to",
        r#""hook_event_name":"PermissionRequest","tool_name":"Bash""#,
    );
    env.wait_status(&id, Status::NeedsYou);
    assert_eq!(
        env.session(&id).agent_session_id.as_deref(),
        Some("cleared-to")
    );

    send_hook(
        &env,
        &id,
        "resumed-as",
        r#""hook_event_name":"UserPromptSubmit""#,
    );
    std::thread::sleep(Duration::from_millis(700));
    assert_eq!(
        env.session(&id).status,
        Status::NeedsYou,
        "the old conversation is no longer its own"
    );
}

/// Reports a turn with OSC 7501, then waits.
const PROGRAM_STATUS_STUB: &str = r#"printf '\033]7501;state=working\007'
sleep 1
printf '\033]7501;state=done\007'
sleep 30
"#;

/// Opening a stopped session is not something its agent did: an agent that reports a
/// turn while loading, before the owner has typed, leaves the row's age alone.
#[test]
fn resuming_keeps_the_age_through_the_agents_startup_report() {
    let mut env = TestEnv::new("resumeage");
    env.stub("claude", PROGRAM_STATUS_STUB);
    env.start_daemon();
    let session = env.create(Agent::Claude);
    env.wait_status(&session.id, Status::Done);
    assert!(matches!(
        env.connect().request(&Request::Kill {
            session: session.id.clone()
        }),
        Response::Done
    ));
    wait_until("ended", || !env.session(&session.id).live);
    let stopped_at = env.session(&session.id).last_activity_at;
    std::thread::sleep(Duration::from_millis(50));
    match env.connect().request(&Request::Resume {
        session: session.id.clone(),
        term: None,
        cwd: None,
    }) {
        Response::Created { .. } => {}
        other => panic!("unexpected {other:?}"),
    }
    // The app marks the opened session seen at once; that is not asking for work.
    assert!(matches!(
        env.connect().request(&Request::Seen {
            session: session.id.clone()
        }),
        Response::Done
    ));
    env.wait_status(&session.id, Status::Working);
    env.wait_status(&session.id, Status::Done);
    assert_eq!(env.session(&session.id).last_activity_at, stopped_at);
}

/// Claude Code can deliver a tool hook after its turn has ended; the agent's own status
/// report wins, so the session does not become working again.
#[test]
fn a_late_tool_hook_does_not_restart_a_finished_turn() {
    let mut env = TestEnv::new("latehook");
    env.stub("claude", PROGRAM_STATUS_STUB);
    env.start_daemon();
    let session = env.create(Agent::Claude);
    env.wait_status(&session.id, Status::Working);
    env.wait_status(&session.id, Status::Done);
    let payload = ForwardedPayload {
        ancestors: None,
        agent: "claude".into(),
        raw: format!(
            r#"{{"session_id":"{}","hook_event_name":"PostToolUse","tool_name":"Bash"}}"#,
            session.id
        ),
        session: Some(session.id.clone()),
    };
    let mut hooks = UnixStream::connect(env.host_dir().join("hooks.sock")).unwrap();
    writeln!(hooks, "{}", serde_json::to_string(&payload).unwrap()).unwrap();
    drop(hooks);
    std::thread::sleep(Duration::from_millis(700));
    assert_eq!(env.session(&session.id).status, Status::Done);
}

/// Details a status line reports reach the client following that session, with the
/// branch read from the folder's `.git`, and never reach the index or the log.
#[test]
fn details_reach_followers_and_stay_in_memory() {
    let mut env = TestEnv::new("details");
    env.stub("claude", RECORDING_STUB);
    std::fs::create_dir_all(env.work().join(".git")).unwrap();
    std::fs::write(env.work().join(".git/HEAD"), "ref: refs/heads/feature-x\n").unwrap();
    env.start_daemon();
    let session = env.create(Agent::Claude);

    let mut follower = env.connect();
    assert!(matches!(
        follower.request(&Request::Subscribe { usage: false }),
        Response::Done
    ));
    follower.send(&Request::FollowDetails {
        session: Some(session.id.clone()),
    });
    let first = loop {
        match follower.next_response() {
            Response::DetailsChanged {
                session: id,
                details,
            } if id == session.id => {
                break details;
            }
            _ => continue,
        }
    };
    assert_eq!(first.branch.as_deref(), Some("feature-x"));
    assert_eq!(first.model, None, "nothing reported yet");

    let payload = ForwardedPayload {
        ancestors: None,
        agent: "details".into(),
        raw: r#"{"model":"MODEL-MARK-77","context_used_percent":62.0,"context_left_percent":38.0,"cost_usd":0.42,"context_window":999999}"#.into(),
        session: Some(session.id.clone()),
    };
    let mut hooks = UnixStream::connect(env.host_dir().join("hooks.sock")).unwrap();
    writeln!(hooks, "{}", serde_json::to_string(&payload).unwrap()).unwrap();
    drop(hooks);
    let reported = loop {
        match follower.next_response() {
            Response::DetailsChanged { details, .. } if details.model.is_some() => break details,
            _ => continue,
        }
    };
    assert_eq!(reported.model.as_deref(), Some("MODEL-MARK-77"));
    assert_eq!(reported.context_used_percent, Some(62.0));
    assert_eq!(reported.cost_usd, Some(0.42));
    assert_eq!(reported.branch.as_deref(), Some("feature-x"));

    assert!(!contains(&env.index_bytes(), "MODEL-MARK-77"));
    assert!(!contains(&env.index_bytes(), "999999"));
    assert!(!env.log().contains("MODEL-MARK-77"));
}

#[test]
fn agents_are_told_marked_up_links_open() {
    let mut env = TestEnv::new("links");
    env.stub(
        "claude",
        r#"if [ "$1" = "agents" ]; then echo '[]'; exit 0; fi
printf 'links=%s\n' "${FORCE_HYPERLINK-unset}" >> "$STUB_ARGS"
sleep 30
"#,
    );
    env.start_daemon();
    env.create(Agent::Claude);
    wait_until("stub environment", || {
        std::fs::read_to_string(env.root.join("stub-args.txt"))
            .is_ok_and(|seen| seen.contains("links=1"))
    });
}

/// The app opened from the Dock has no locale on macOS, and `pbcopy`, which Claude Code
/// runs on a mouse selection, then garbles every character beyond ASCII.
#[test]
fn agents_read_text_as_utf8_unless_the_owner_chose_a_locale() {
    let added = if cfg!(target_os = "macos") {
        "ctype=en_US.UTF-8 lang=unset"
    } else {
        "ctype=unset lang=unset"
    };
    for (name, lang, expected) in [
        ("locale-none", None, added),
        (
            "locale-own",
            Some("id_ID.UTF-8"),
            "ctype=unset lang=id_ID.UTF-8",
        ),
    ] {
        let mut env = TestEnv::new(name);
        env.stub(
            "claude",
            r#"if [ "$1" = "agents" ]; then echo '[]'; exit 0; fi
printf 'ctype=%s lang=%s\n' "${LC_CTYPE-unset}" "${LANG-unset}" >> "$STUB_ARGS"
sleep 30
"#,
        );
        let mut host = env.command();
        for variable in ["LANG", "LC_ALL", "LC_CTYPE"] {
            host.env_remove(variable);
        }
        if let Some(lang) = lang {
            host.env("LANG", lang);
        }
        env.spawn_daemon(&mut host);
        env.create(Agent::Claude);
        let seen = || std::fs::read_to_string(env.root.join("stub-args.txt")).unwrap_or_default();
        wait_until("stub environment", || seen().ends_with('\n'));
        assert_eq!(seen().trim_end(), expected);
    }
}

#[test]
fn launched_agents_do_not_inherit_a_parent_agent_session() {
    let mut env = TestEnv::new("markers");
    env.stub(
        "claude",
        r#"if [ "$1" = "agents" ]; then echo '[]'; exit 0; fi
printf 'child=%s code=%s bedrock=%s\n' "${CLAUDE_CODE_CHILD_SESSION-unset}" "${CLAUDECODE-unset}" "${CLAUDE_CODE_USE_BEDROCK-unset}" >> "$STUB_ARGS"
sleep 30
"#,
    );
    // The host was started from inside another agent's session.
    let child = env
        .command()
        .arg("daemon")
        .env("CLAUDE_CODE_CHILD_SESSION", "1")
        .env("CLAUDECODE", "1")
        .env("CLAUDE_CODE_USE_BEDROCK", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    env.daemons.push(child);
    let socket = env.host_dir().join("agentd.sock");
    wait_until("host socket", || UnixStream::connect(&socket).is_ok());

    env.create(Agent::Claude);
    wait_until("stub environment", || {
        std::fs::read_to_string(env.root.join("stub-args.txt"))
            .is_ok_and(|seen| seen.contains("child=unset code=unset bedrock=1"))
    });
}

#[test]
fn a_host_crash_restarts_what_ran_with_the_agent_resume() {
    let mut env = TestEnv::new("restart");
    env.stub("claude", RECORDING_STUB);
    env.start_daemon();
    let session = env.create(Agent::Claude);
    let unsaved = env.create(Agent::Claude);
    wait_until("stubs started", || {
        std::fs::read_to_string(env.root.join("stub-args.txt"))
            .is_ok_and(|args| args.matches("--session-id").count() == 2)
    });
    // Claude Code saved the first conversation; the second never had a message.
    env.claude_transcript(&session.id, "Saved");

    // The host dies without cleaning up.
    let mut crashed = env.daemons.pop().unwrap();
    crashed.kill().unwrap();
    crashed.wait().unwrap();
    std::fs::write(env.root.join("stub-args.txt"), "").unwrap();

    env.start_daemon();
    wait_until("started with the host", || {
        env.session(&session.id).live && env.session(&unsaved.id).live
    });
    assert_eq!(env.session(&session.id).name, "claude-1");
    wait_until("start arguments", || {
        std::fs::read_to_string(env.root.join("stub-args.txt")).is_ok_and(|args| {
            args.contains(&format!("--resume\n{}\n", session.id))
                && args.contains(&format!("--session-id\n{}\n", unsaved.id))
        })
    });
    assert!(matches!(
        env.connect().request(&Request::Resume {
            session: session.id.clone(),
            term: None,
            cwd: None,
        }),
        Response::Error {
            code: ErrorCode::AlreadyLive,
            ..
        }
    ));
}

#[test]
fn failures_are_specific_and_record_nothing() {
    let mut env = TestEnv::new("failures");
    env.start_daemon();
    let mut conn = env.connect();
    match conn.request(&Request::New {
        agent: Agent::Codex,
        cwd: env.work().to_string_lossy().into_owned(),
        args: vec![],
        term: None,
        name: None,
        group: None,
    }) {
        Response::Error { code, message } => {
            assert_eq!(code, ErrorCode::AgentNotFound);
            assert!(message.contains(Agent::Codex.binary()));
        }
        other => panic!("unexpected {other:?}"),
    }
    env.stub("agy", INTERACTIVE_STUB);
    match conn.request(&Request::New {
        agent: Agent::Agy,
        cwd: "/no/such/folder".into(),
        args: vec![],
        term: None,
        name: None,
        group: None,
    }) {
        Response::Error { code, message } => {
            assert_eq!(code, ErrorCode::FolderNotFound);
            assert!(message.contains("/no/such/folder"));
        }
        other => panic!("unexpected {other:?}"),
    }
    assert!(env.sessions().is_empty());

    // Garbage closes only that connection.
    conn.send_frame(&Frame::Control(b"{not json".to_vec()));
    assert!(matches!(
        conn.next_response(),
        Response::Error {
            code: ErrorCode::BadRequest,
            ..
        }
    ));
    assert!(env.sessions().is_empty());

    let mut stranger = Conn::open(&env.host_dir().join("agentd.sock"));
    assert!(matches!(
        stranger.request(&Request::Hello {
            protocol: PROTOCOL_VERSION + 1
        }),
        Response::Error {
            code: ErrorCode::ProtocolMismatch,
            ..
        }
    ));
}

/// The calls the desktop app's session list makes: list and follow changes, start a
/// session, attach to it, and report host errors.
#[test]
fn app_client_lists_starts_attaches_and_reports_errors() {
    let mut env = TestEnv::new("appclient");
    env.stub("agy", INTERACTIVE_STUB);
    env.start_daemon();
    let paths = hq_client::HostPaths::in_dir(env.host_dir());

    let (mut feed, catalog) = hq_client::SessionFeed::open(&paths, false).unwrap();
    assert!(
        catalog
            .sessions
            .iter()
            .all(|session| session.origin == hq_protocol::Origin::External)
    );
    let (changes, changed) = mpsc::channel();
    std::thread::spawn(move || {
        while let Ok(Some(change)) = feed.next_change() {
            if let hq_client::Change::Session(session) = change
                && changes.send(session).is_err()
            {
                return;
            }
        }
    });

    let created = hq_client::create_session(&paths, Agent::Agy, &env.work(), None).unwrap();
    assert_eq!(created.agent, Agent::Agy);
    let deadline = Instant::now() + WAIT;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let session = changed
            .recv_timeout(left)
            .expect("the new session is reported");
        if session.id == created.id {
            break;
        }
    }

    let client = hq_client::attach(&paths, &created.id, 80, 24).unwrap();
    let (output, seen) = mpsc::channel();
    std::thread::spawn(move || {
        let mut reader = client.reader;
        let mut text = String::new();
        while let Ok(Some(frame)) = read_frame(&mut reader) {
            if let Frame::Output(bytes) = frame {
                text.push_str(&String::from_utf8_lossy(&bytes));
                if text.contains("stub-ready") {
                    let _ = output.send(());
                    return;
                }
            }
        }
    });
    seen.recv_timeout(WAIT).expect("the agent's output arrives");

    let missing_folder =
        hq_client::create_session(&paths, Agent::Agy, Path::new("/no/such/folder"), None)
            .unwrap_err();
    assert!(
        format!("{missing_folder:#}").contains("/no/such/folder"),
        "{missing_folder:#}"
    );
    let Err(unknown) = hq_client::attach(&paths, "no-such-session", 80, 24) else {
        panic!("attaching to an unknown session must fail");
    };
    assert!(
        format!("{unknown:#}").contains("no-such-session"),
        "{unknown:#}"
    );

    // A hang-up, then the pane's Resume.
    assert!(matches!(
        env.connect().request(&Request::Kill {
            session: created.id.clone()
        }),
        Response::Done
    ));
    env.wait_status(&created.id, Status::Inactive);
    hq_client::remove_from_sidebar(&paths, std::slice::from_ref(&created.id)).unwrap();
    let resumed = hq_client::resume(&paths, &created.id).unwrap();
    assert!(resumed.live);
    assert!(
        resumed.in_sidebar,
        "resuming here puts the session back in the sidebar"
    );
    hq_client::rename(&paths, &created.id, "renamed-agy").unwrap();
    assert_eq!(env.session(&created.id).name, "renamed-agy");
    assert!(env.session(&created.id).owner_named);
    hq_client::rename(&paths, &created.id, "  ").unwrap();
    let cleared = env.session(&created.id);
    assert!(
        cleared.name.starts_with("agy-") && !cleared.owner_named,
        "a blank name gives back a generated one: {}",
        cleared.name
    );
}

#[test]
fn cli_starts_the_host_and_manages_sessions() {
    let env = TestEnv::new("cli");
    env.stub("agy", INTERACTIVE_STUB);
    let work = env.work();
    let work = work.to_string_lossy();

    let started = env.hq(&["new", "agy", "--detach", "--cwd", &work]);
    assert!(started.status.success(), "{started:?}");
    assert!(String::from_utf8_lossy(&started.stdout).contains("agy-1 (agy) running in"));

    let listed = env.hq(&["ls"]);
    let text = String::from_utf8_lossy(&listed.stdout);
    let line = text
        .lines()
        .find(|line| line.contains("agy-1"))
        .expect(&text);
    assert!(line.ends_with("work"), "the folder is on the row: {text}");
    assert!(
        !text.contains("Ungrouped"),
        "no heading without groups: {text}"
    );

    assert!(
        env.hq(&["rename", "agy-1", "landing-hero"])
            .status
            .success()
    );
    let duplicate = env.hq(&["new", "agy", "-d", "--name", "landing-hero", "--cwd", &work]);
    assert!(!duplicate.status.success());
    assert!(String::from_utf8_lossy(&duplicate.stderr).contains("already used"));
    let json = env.hq(&["ls", "--json"]);
    let sessions: Vec<SessionInfo> = serde_json::from_slice::<Vec<SessionInfo>>(&json.stdout)
        .unwrap()
        .into_iter()
        .filter(|session| session.origin != hq_protocol::Origin::External)
        .collect();
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0].name, "landing-hero");

    let refused = env.hq(&["stop"]);
    assert!(!refused.status.success());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("--yes"));

    assert!(env.hq(&["kill", "landing-hero"]).status.success());
    env.wait_status(&sessions[0].id, Status::Inactive);

    // A command right after `stop` reaches a fresh host, never the stopping one.
    assert!(
        env.hq(&["new", "agy", "--detach", "--cwd", &work])
            .status
            .success()
    );
    let stopped = env.hq(&["stop", "--yes"]);
    assert!(stopped.status.success(), "{stopped:?}");
    let restarted = env.hq(&["new", "agy", "--detach", "--cwd", &work]);
    assert!(restarted.status.success(), "{restarted:?}");
    // The fresh host runs the new session and starts again the one the stop ended.
    let live_count = || {
        let listed: Vec<SessionInfo> =
            serde_json::from_slice(&env.hq(&["ls", "--json"]).stdout).unwrap();
        listed.iter().filter(|session| session.live).count()
    };
    wait_until("both running on the fresh host", || live_count() == 2);
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(live_count(), 2);
    assert!(env.hq(&["stop", "--yes"]).status.success());
    wait_until("host gone", || {
        UnixStream::connect(env.host_dir().join("agentd.sock")).is_err()
    });
}

#[test]
fn stop_reports_a_host_its_service_started_again() {
    let mut env = TestEnv::new("restart");
    env.start_daemon();
    let first_id = env.daemons[0].id();
    let lock = std::fs::read_to_string(env.host_dir().join("agentd.lock")).unwrap();
    assert_eq!(lock.trim(), first_id.to_string(), "the lock names its host");
    // A service: a new host as soon as the first is gone.
    let mut first = env.daemons.remove(0);
    let mut again = env.command();
    again
        .arg("daemon")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let service = std::thread::spawn(move || {
        first.wait().unwrap();
        again.spawn().unwrap()
    });
    let stopped = env.hq(&["stop", "--yes"]);
    assert!(stopped.status.success(), "{stopped:?}");
    assert!(
        String::from_utf8_lossy(&stopped.stdout).contains("Stopped the host"),
        "{stopped:?}"
    );
    let second = service.join().unwrap();
    let second_id = second.id();
    env.daemons.push(second);
    wait_until("the new host names itself", || {
        std::fs::read_to_string(env.host_dir().join("agentd.lock"))
            .is_ok_and(|lock| lock.trim() == second_id.to_string())
    });
}

#[test]
fn stop_ends_running_sessions_and_the_next_host_starts_them() {
    let mut env = TestEnv::new("stop");
    env.stub("agy", INTERACTIVE_STUB);
    env.start_daemon();
    let session = env.create(Agent::Agy);
    assert!(matches!(
        env.connect().request(&Request::Stop {}),
        Response::Done
    ));
    let mut host = env.daemons.pop().unwrap();
    let status = host.wait().unwrap();
    assert!(status.success());

    env.start_daemon();
    let listed = env.session(&session.id);
    assert!(listed.in_sidebar, "a host stop removes nothing");
    assert!(listed.starting || listed.live, "{listed:?}");
    wait_until("started again", || {
        let session = env.session(&session.id);
        session.live && !session.starting
    });
}

/// Records the folder it starts in, reports itself idle with OSC 7501 shortly after, and
/// exits 0 on `/quit`.
const STARTING_STUB: &str = r#"if [ "$1" = "agents" ]; then echo '[]'; exit 0; fi
printf '%s\n' "$PWD" >> "$STUB_ARGS"
printf 'stub-ready\n'
sleep 0.3
printf '\033]7501;state=done\007'
while read line; do
  case "$line" in
    /quit) exit 0 ;;
  esac
done
"#;

#[test]
fn sessions_start_with_the_host_in_sidebar_order_and_failures_stay_inactive() {
    let mut env = TestEnv::new("starts");
    env.stub("claude", STARTING_STUB);
    env.start_daemon();
    let mut created = Vec::new();
    for folder in ["alpha", "beta", "gone", "quit"] {
        let cwd = env.work().join(folder);
        std::fs::create_dir_all(&cwd).unwrap();
        let session = match env.connect().request(&Request::New {
            agent: Agent::Claude,
            cwd: cwd.to_string_lossy().into_owned(),
            args: vec![],
            term: None,
            name: None,
            group: None,
        }) {
            Response::Created { session } => session,
            other => panic!("unexpected create answer {other:?}"),
        };
        // One group each, in this order, fixes the sidebar's order.
        assert!(matches!(
            env.connect().request(&Request::NewGroup {
                name: Some(folder.to_owned()),
                session: Some(session.id.clone()),
            }),
            Response::GroupCreated { .. }
        ));
        created.push(session);
    }
    let [alpha, beta, gone, quit] = <[SessionInfo; 4]>::try_from(created).unwrap();
    let mut viewer = env.connect();
    assert!(matches!(
        viewer.request(&Request::Attach {
            session: quit.id.clone(),
            cols: 80,
            rows: 24
        }),
        Response::Attached { .. }
    ));
    viewer.output_until("stub-ready");
    viewer.send_frame(&Frame::Input(b"/quit\n".to_vec()));
    wait_until("quit", || !env.session(&quit.id).live);
    let quit_row = env.session(&quit.id);
    assert!(quit_row.in_sidebar, "a quit keeps the session");
    assert_eq!(quit_row.status, Status::Inactive);

    assert!(matches!(
        env.connect().request(&Request::Stop {}),
        Response::Done
    ));
    env.daemons.pop().unwrap().wait().unwrap();
    std::fs::remove_dir_all(env.work().join("gone")).unwrap();
    std::fs::write(env.root.join("stub-args.txt"), "").unwrap();

    env.start_daemon();
    for session in [&alpha, &beta, &gone] {
        let listed = env.session(&session.id);
        assert!(listed.starting || listed.live, "{listed:?}");
    }
    assert!(!env.session(&quit.id).starting, "inactive stays inactive");
    wait_until("all settled", || {
        [&alpha, &beta, &gone]
            .iter()
            .all(|session| !env.session(&session.id).starting)
    });
    assert!(env.session(&alpha.id).live);
    assert!(env.session(&beta.id).live);
    let failed = env.session(&gone.id);
    assert!(!failed.live);
    assert_eq!(failed.status, Status::Inactive);
    let reason = failed.start_error.expect("a start failure").reason;
    assert!(reason.contains("does not exist"), "{reason}");
    assert!(!env.session(&quit.id).live);

    let started = std::fs::read_to_string(env.root.join("stub-args.txt")).unwrap();
    let alpha_at = started.find("/alpha").expect("alpha started");
    let beta_at = started.find("/beta").expect("beta started");
    assert!(alpha_at < beta_at, "sidebar order: {started}");
    assert!(!started.contains("/quit"), "{started}");
}

/// Never reports itself, so each start waits the full readiness time.
const SILENT_STUB: &str = r#"if [ "$1" = "agents" ]; then echo '[]'; exit 0; fi
printf '%s\n' "$PWD" >> "$STUB_ARGS"
sleep 60
"#;

#[test]
fn a_session_asked_for_starts_ahead_of_its_turn() {
    let mut env = TestEnv::new("ahead");
    env.stub("claude", SILENT_STUB);
    env.start_daemon();
    let mut created = Vec::new();
    for folder in ["first", "second", "third"] {
        let cwd = env.work().join(folder);
        std::fs::create_dir_all(&cwd).unwrap();
        let session = match env.connect().request(&Request::New {
            agent: Agent::Claude,
            cwd: cwd.to_string_lossy().into_owned(),
            args: vec![],
            term: None,
            name: None,
            group: None,
        }) {
            Response::Created { session } => session,
            other => panic!("unexpected create answer {other:?}"),
        };
        assert!(matches!(
            env.connect().request(&Request::NewGroup {
                name: Some(folder.to_owned()),
                session: Some(session.id.clone()),
            }),
            Response::GroupCreated { .. }
        ));
        created.push(session);
    }
    assert!(matches!(
        env.connect().request(&Request::Stop {}),
        Response::Done
    ));
    env.daemons.pop().unwrap().wait().unwrap();

    env.start_daemon();
    let third = &created[2];
    assert!(env.session(&third.id).starting);
    match env.connect().request(&Request::Resume {
        session: third.id.clone(),
        term: None,
        cwd: None,
    }) {
        Response::Created { session } => assert!(session.live),
        other => panic!("unexpected resume answer {other:?}"),
    }
    assert!(
        !env.session(&created[1].id).live,
        "the second waits while the first gets ready"
    );
    assert!(
        env.session(&third.id).starting,
        "starting until it is ready"
    );
}

/// Reads lines like a prompt: exactly `/quit` exits 0, `crash` exits 3. Ctrl-U clears
/// the line in the terminal's line editing, as agy's Ctrl-U clears its prompt, so a
/// draft left in front of `/quit` keeps the stub running.
const EXITING_STUB: &str = r#"printf 'stub-ready\n'
while read line; do
  case "$line" in
    /quit) exit 0 ;;
    crash) exit 3 ;;
  esac
done
"#;

/// Ignores its exit command and being hung up.
const STUBBORN_STUB: &str = r#"trap '' HUP
printf 'stub-ready\n'
while :; do sleep 1; done
"#;

#[test]
fn closing_quits_with_the_agents_keys_and_leaves_the_sidebar() {
    let mut env = TestEnv::new("close");
    env.stub("agy", EXITING_STUB);
    env.start_daemon();
    let session = env.create(Agent::Agy);
    let mut viewer = env.connect();
    assert!(matches!(
        viewer.request(&Request::Attach {
            session: session.id.clone(),
            cols: 80,
            rows: 24
        }),
        Response::Attached { .. }
    ));
    viewer.output_until("stub-ready");
    viewer.send_frame(&Frame::Input(b"half-typed".to_vec()));
    assert!(matches!(
        env.connect().request(&Request::Close {
            session: session.id.clone()
        }),
        Response::Done
    ));
    wait_until("closed", || !env.session(&session.id).live);
    let closed = env.session(&session.id);
    assert!(!closed.in_sidebar);
    assert!(env.log().contains("exit_code=0"), "{}", env.log());
    assert!(!env.log().contains("close fell back"), "{}", env.log());
}

#[test]
fn only_sessions_running_at_a_crash_start_again() {
    let mut env = TestEnv::new("interrupt");
    env.stub("agy", EXITING_STUB);
    env.start_daemon();
    let running = env.create(Agent::Agy);
    let exited = env.create(Agent::Agy);
    let closed = env.create(Agent::Agy);
    let mut viewer = env.connect();
    assert!(matches!(
        viewer.request(&Request::Attach {
            session: exited.id.clone(),
            cols: 80,
            rows: 24
        }),
        Response::Attached { .. }
    ));
    viewer.output_until("stub-ready");
    viewer.send_frame(&Frame::Input(b"/quit\r".to_vec()));
    wait_until("agent exited", || !env.session(&exited.id).live);
    assert!(matches!(
        env.connect().request(&Request::Close {
            session: closed.id.clone()
        }),
        Response::Done
    ));
    wait_until("closed", || !env.session(&closed.id).live);

    let mut crashed = env.daemons.pop().unwrap();
    crashed.kill().unwrap();
    crashed.wait().unwrap();
    env.start_daemon();
    wait_until("running one started again", || {
        env.session(&running.id).live
    });
    let quit = env.session(&exited.id);
    assert!(!quit.live && !quit.starting, "the agent ended itself");
    assert!(quit.in_sidebar);
    let gone = env.session(&closed.id);
    assert!(!gone.live && !gone.in_sidebar, "closed on purpose");
}

#[test]
fn hq_close_waits_for_the_agent_and_reports() {
    let mut env = TestEnv::new("hqclose");
    env.stub("agy", EXITING_STUB);
    env.start_daemon();
    let work = env.work().to_string_lossy().into_owned();
    assert!(
        env.hq(&["new", "agy", "--detach", "--cwd", &work])
            .status
            .success()
    );
    let closed = env.hq(&["close", "agy-1"]);
    assert!(closed.status.success(), "{closed:?}");
    assert_eq!(String::from_utf8_lossy(&closed.stdout), "Closed agy-1\n");
    let listed = String::from_utf8_lossy(&env.hq(&["ls"]).stdout).into_owned();
    assert!(!listed.contains("agy-1"), "{listed}");
}

#[test]
fn quitting_inside_or_a_crash_keeps_the_session_inactive() {
    let mut env = TestEnv::new("quit");
    env.stub("agy", EXITING_STUB);
    env.start_daemon();
    for line in ["/quit\n", "crash\n"] {
        let session = env.create(Agent::Agy);
        let mut viewer = env.connect();
        assert!(matches!(
            viewer.request(&Request::Attach {
                session: session.id.clone(),
                cols: 80,
                rows: 24
            }),
            Response::Attached { .. }
        ));
        viewer.output_until("stub-ready");
        viewer.send_frame(&Frame::Input(line.as_bytes().to_vec()));
        wait_until("ended", || !env.session(&session.id).live);
        let ended = env.session(&session.id);
        assert!(ended.in_sidebar, "{line:?}");
        assert!(!ended.starting, "{line:?}");
        assert_eq!(ended.status, Status::Inactive);
    }
}

#[test]
fn an_agent_that_ignores_closing_is_hung_up_then_killed() {
    let mut env = TestEnv::new("stubborn");
    env.stub("agy", STUBBORN_STUB);
    env.start_daemon();
    let session = env.create(Agent::Agy);
    let mut viewer = env.connect();
    assert!(matches!(
        viewer.request(&Request::Attach {
            session: session.id.clone(),
            cols: 80,
            rows: 24
        }),
        Response::Attached { .. }
    ));
    viewer.output_until("stub-ready");
    assert!(matches!(
        env.connect().request(&Request::Close {
            session: session.id.clone()
        }),
        Response::Done
    ));
    let closing = env.session(&session.id);
    assert!(
        closing.live && !closing.in_sidebar,
        "the session leaves the sidebar before its agent has stopped"
    );
    let deadline = Instant::now() + Duration::from_secs(25);
    while env.session(&session.id).live {
        assert!(Instant::now() < deadline, "still running: {}", env.log());
        std::thread::sleep(Duration::from_millis(200));
    }
    let log = env.log();
    assert!(log.contains("close fell back to hangup agent=agy"), "{log}");
    assert!(log.contains("close killed agent=agy ok=true"), "{log}");
    assert!(!env.session(&session.id).in_sidebar);
}

/// A host left running by an older version (as after an upgrade) refuses this
/// version's `Hello`; `hq stop` still stops it, through the `Hello` and `Stop` every
/// version understands, and other commands say to run `hq stop` instead of failing to
/// start a second host.
#[test]
fn stop_reaches_a_host_of_another_version() {
    let env = TestEnv::new("oldhost");
    std::fs::create_dir_all(env.host_dir()).unwrap();
    let listener =
        std::os::unix::net::UnixListener::bind(env.host_dir().join("agentd.sock")).unwrap();
    let old = PROTOCOL_VERSION - 1;
    let (stopped_tx, stopped) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let stream = stream.unwrap();
            let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
            let mut writer = stream;
            let reply = |writer: &mut UnixStream, json: String| {
                write_frame(writer, &Frame::Control(json.into_bytes())).unwrap();
            };
            let Ok(Some(Frame::Control(hello))) = read_frame(&mut reader) else {
                continue;
            };
            let hello: serde_json::Value = serde_json::from_slice(&hello).unwrap();
            let protocol = hello["protocol"].as_u64().unwrap();
            if protocol != u64::from(old) {
                // Worded as hosts of protocol 1 to 5 word it.
                reply(
                    &mut writer,
                    format!(
                        r#"{{"type":"error","code":"protocol-mismatch","message":"client speaks protocol {protocol}, host speaks protocol {old}; restart the host with `hq stop`"}}"#
                    ),
                );
                continue;
            }
            reply(
                &mut writer,
                format!(r#"{{"type":"welcome","protocol":{old},"version":"0.0.0"}}"#),
            );
            if let Ok(Some(Frame::Control(request))) = read_frame(&mut reader) {
                let request: serde_json::Value = serde_json::from_slice(&request).unwrap();
                stopped_tx
                    .send(request["type"].as_str().unwrap().to_owned())
                    .unwrap();
                reply(&mut writer, r#"{"type":"done"}"#.to_owned());
            }
        }
    });

    let listed = env.hq(&["ls"]);
    assert!(!listed.status.success());
    let said = String::from_utf8_lossy(&listed.stderr).into_owned();
    assert!(said.contains("restart the host with `hq stop`"), "{said}");

    let refused = env.hq(&["stop"]);
    assert!(
        !refused.status.success(),
        "no terminal to ask, and no --yes"
    );
    assert!(String::from_utf8_lossy(&refused.stderr).contains("--yes"));
    assert!(stopped.try_recv().is_err(), "nothing stopped without --yes");

    let stop = env.hq(&["stop", "--yes"]);
    assert!(stop.status.success(), "{stop:?}");
    assert_eq!(stopped.recv_timeout(WAIT).unwrap(), "stop");
    let said = String::from_utf8_lossy(&stop.stdout).into_owned();
    assert!(said.contains(&format!("protocol {old}")), "{said}");
}

/// A stub `claude` that also answers `claude agents --json` with outside sessions:
/// conversation `conv-outside` (linked) and `conv-unknown` (no history), both as pid 1,
/// which is never a descendant of the host.
const CLAUDE_WITH_OUTSIDE: &str = r#"if [ "$1" = "agents" ]; then
  printf '[{"pid":1,"cwd":"%s","kind":"interactive","sessionId":"conv-outside","startedAt":1000,"status":"busy"},' "$WORK"
  printf '{"pid":1,"cwd":"%s","kind":"interactive","sessionId":"conv-unknown","startedAt":1000,"status":"waiting"}]\n' "$WORK"
  exit 0
fi
printf '%s\n' "$@" >> "$STUB_ARGS"
sleep 30
"#;

/// Lists one Claude session with no known conversation while `$STUB_ARGS.outside`
/// exists, and none otherwise.
const CLAUDE_OUTSIDE_COMING_AND_GOING: &str = r#"if [ "$1" = "agents" ]; then
  if [ -e "$STUB_ARGS.outside" ]; then
    printf '[{"pid":1,"cwd":"%s","kind":"interactive","sessionId":"conv-unknown","startedAt":1000,"status":"waiting"}]\n' "$WORK"
  else
    echo '[]'
  fi
  exit 0
fi
sleep 30
"#;

const TITLE_SECRET: &str = "TITLE-SECRET-91";

/// Answers `account/rateLimits/read` like `codex app-server`, recording each start;
/// fails while `<STUB_ARGS>.fail` exists.
const CODEX_USAGE_STUB: &str = r#"[ "$1" = app-server ] || { sleep 30; exit 0; }
echo started >> "$STUB_ARGS"
[ -e "$STUB_ARGS.fail" ] && exit 1
while read line; do
  case "$line" in
    *rateLimits*) echo '{"id":2,"result":{"rateLimits":{"primary":{"usedPercent":42,"windowDurationMins":300,"resetsAt":4102444800}}}}' ;;
    *account/read*) echo '{"id":3,"result":{"account":{"type":"chatgpt","email":"someone@example.com","planType":"plus"}}}' ;;
  esac
done
"#;

impl TestEnv {
    fn claude_transcript(&self, id: &str, title: &str) -> PathBuf {
        let path = self
            .root
            .join("home/.claude/projects/-work")
            .join(format!("{id}.jsonl"));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(
            &path,
            format!(
                "{{\"type\":\"user\",\"cwd\":\"{}\",\"message\":{{\"content\":\"PROMPT-TEXT\"}}}}\n{{\"type\":\"ai-title\",\"aiTitle\":\"{title}\",\"sessionId\":\"{id}\"}}\n",
                self.work().display()
            ),
        )
        .unwrap();
        path
    }

    fn age_file(path: &Path, days: u64) {
        let file = std::fs::OpenOptions::new().write(true).open(path).unwrap();
        file.set_modified(std::time::SystemTime::now() - Duration::from_secs(days * 86_400))
            .unwrap();
    }

    fn index_bytes(&self) -> Vec<u8> {
        let mut bytes = Vec::new();
        for suffix in ["", "-wal"] {
            let path = format!("{}{suffix}", self.host_dir().join("state.db").display());
            bytes.extend(std::fs::read(path).unwrap_or_default());
        }
        bytes
    }
}

fn contains(haystack: &[u8], needle: &str) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle.as_bytes())
}

/// Removing past conversations: Claude Code's transcript and the folder beside it go
/// to the Trash, Codex runs its own archive and delete, agy is refused, and a removed
/// conversation is no longer offered.
#[test]
fn past_conversations_are_removed_the_way_their_agent_allows() {
    let mut env = TestEnv::new("remove");
    let transcript = env.claude_transcript("conv-gone", "Old work");
    std::fs::create_dir_all(transcript.with_extension("").join("subagents")).unwrap();
    let rollout = |id: &str| {
        let path = env.root.join(format!(
            "home/.codex/sessions/2026/10/20/rollout-{id}.jsonl"
        ));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(
            &path,
            format!(
                "{{\"type\":\"session_meta\",\"payload\":{{\"id\":\"{id}\",\"cwd\":\"{}\",\"source\":\"cli\"}}}}\n{{\"type\":\"response_item\",\"payload\":{{}}}}\n",
                env.work().display()
            ),
        )
        .unwrap();
    };
    rollout("11111111-1111-1111-1111-111111111111");
    rollout("22222222-2222-2222-2222-222222222222");
    env.stub(
        "codex",
        r#"echo "$@" >> "$STUB_ARGS"; [ "$1" = archive ] || [ "$1" = delete ]"#,
    );
    let trash = env.root.join("trash");
    let mut daemon = env.command();
    daemon.env("HQ_TRASH_DIR", &trash);
    env.daemons.push(
        daemon
            .arg("daemon")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let socket = env.host_dir().join("agentd.sock");
    wait_until("host socket", || UnixStream::connect(&socket).is_ok());
    let row = |env: &TestEnv, conversation: &str| {
        env.sessions()
            .into_iter()
            .find(|session| session.agent_session_id.as_deref() == Some(conversation))
    };
    wait_until("history imported", || {
        row(&env, "conv-gone").is_some()
            && row(&env, "22222222-2222-2222-2222-222222222222").is_some()
    });
    let mut conn = env.connect();
    let mut remove = |session: String, way: hq_protocol::RemoveWay| {
        conn.request(&Request::RemoveConversation { session, way })
    };

    let claude = row(&env, "conv-gone").unwrap();
    assert!(matches!(
        remove(claude.id.clone(), hq_protocol::RemoveWay::Delete),
        Response::Error {
            code: ErrorCode::BadRequest,
            ..
        }
    ));
    assert!(matches!(
        remove(claude.id.clone(), hq_protocol::RemoveWay::Trash),
        Response::Done
    ));
    assert!(!transcript.exists());
    assert!(trash.join("conv-gone.jsonl").is_file());
    assert!(
        trash.join("conv-gone/subagents").is_dir(),
        "the folder beside it too"
    );
    assert_eq!(
        row(&env, "conv-gone").map(|session| session.offered),
        Some(false)
    );

    let archived = row(&env, "11111111-1111-1111-1111-111111111111").unwrap();
    assert!(matches!(
        remove(archived.id, hq_protocol::RemoveWay::Archive),
        Response::Done
    ));
    let deleted = row(&env, "22222222-2222-2222-2222-222222222222").unwrap();
    assert!(matches!(
        remove(deleted.id, hq_protocol::RemoveWay::Delete),
        Response::Done
    ));
    let ran = std::fs::read_to_string(env.root.join("stub-args.txt")).unwrap();
    assert!(
        ran.contains("archive 11111111-1111-1111-1111-111111111111"),
        "{ran}"
    );
    assert!(
        ran.contains("delete --force 22222222-2222-2222-2222-222222222222"),
        "{ran}"
    );
}

/// Add sessions offers a past conversation only while its agent keeps it and when the
/// owner started it: a scripted run is not offered, and one the agent deleted stops
/// being offered without the row going away.
#[test]
fn past_conversations_are_offered_only_while_kept_and_owner_started() {
    let mut env = TestEnv::new("offered");
    let typed = env.claude_transcript("conv-typed", "Typed work");
    let scripted = env.claude_transcript("conv-scripted", "Scripted work");
    std::fs::write(
        &scripted,
        format!(
            "{{\"type\":\"user\",\"cwd\":\"{}\",\"entrypoint\":\"sdk-cli\"}}\n",
            env.work().display()
        ),
    )
    .unwrap();
    let mut daemon = env.command();
    daemon.env("HQ_HISTORY_INTERVAL_SECS", "1");
    env.daemons.push(
        daemon
            .arg("daemon")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let socket = env.host_dir().join("agentd.sock");
    wait_until("host socket", || UnixStream::connect(&socket).is_ok());
    let offered = |env: &TestEnv, conversation: &str| {
        env.sessions()
            .into_iter()
            .find(|session| session.agent_session_id.as_deref() == Some(conversation))
            .map(|session| session.offered)
    };
    wait_until("both imported", || {
        offered(&env, "conv-typed").is_some() && offered(&env, "conv-scripted").is_some()
    });
    assert_eq!(offered(&env, "conv-typed"), Some(true));
    assert_eq!(offered(&env, "conv-scripted"), Some(false));

    std::fs::remove_file(&typed).unwrap();
    wait_until("the deleted conversation is no longer offered", || {
        offered(&env, "conv-typed") == Some(false)
    });
}

/// Claude Code writes a conversation's title after its first message, so the title
/// often arrives in a later import pass than the conversation, with no new activity.
#[test]
fn a_title_found_later_reaches_subscribers() {
    let mut env = TestEnv::new("retitle");
    let path = env.claude_transcript("conv-late", "placeholder");
    std::fs::write(
        &path,
        format!(
            "{{\"type\":\"user\",\"cwd\":\"{}\",\"message\":{{\"content\":\"PROMPT-TEXT\"}}}}\n",
            env.work().display()
        ),
    )
    .unwrap();
    TestEnv::age_file(&path, 1);
    let modified = std::fs::metadata(&path).unwrap().modified().unwrap();

    let mut daemon = env.command();
    daemon.env("HQ_HISTORY_INTERVAL_SECS", "1");
    env.daemons.push(
        daemon
            .arg("daemon")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let socket = env.host_dir().join("agentd.sock");
    wait_until("host socket", || UnixStream::connect(&socket).is_ok());
    wait_until("the conversation imported", || {
        env.sessions()
            .iter()
            .any(|session| session.agent_session_id.as_deref() == Some("conv-late"))
    });

    let paths = hq_client::HostPaths::in_dir(env.host_dir());
    let (mut feed, _) = hq_client::SessionFeed::open(&paths, false).unwrap();
    let (changes, changed) = mpsc::channel();
    std::thread::spawn(move || {
        while let Ok(Some(change)) = feed.next_change() {
            if let hq_client::Change::Session(session) = change
                && changes.send(session).is_err()
            {
                return;
            }
        }
    });

    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .open(&path)
        .unwrap();
    writeln!(
        file,
        "{{\"type\":\"ai-title\",\"aiTitle\":\"Late title\",\"sessionId\":\"conv-late\"}}"
    )
    .unwrap();
    // Same activity as before: only the title changed.
    file.set_modified(modified).unwrap();
    drop(file);

    let deadline = Instant::now() + WAIT;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let session = changed
            .recv_timeout(left)
            .expect("the new title is reported");
        if session.agent_session_id.as_deref() == Some("conv-late") {
            assert_eq!(session.title.as_deref(), Some("Late title"));
            break;
        }
    }
}

/// The first list after the host starts already holds past conversations, so Add
/// sessions never opens empty while the import runs.
#[test]
fn the_first_list_waits_for_the_first_history_import() {
    let mut env = TestEnv::new("firstlist");
    // Enough history that the import is still running when the first list comes in.
    for index in 0..1500 {
        env.claude_transcript(&format!("conv-{index}"), "Earlier work");
    }
    env.claude_transcript("conv-first", "First work");
    env.start_daemon();
    let sessions = env.sessions();
    assert!(
        sessions
            .iter()
            .any(|session| session.agent_session_id.as_deref() == Some("conv-first")),
        "{sessions:?}"
    );
}

#[test]
fn history_is_imported_with_titles_never_stored() {
    let mut env = TestEnv::new("history");
    env.claude_transcript("conv-recent", TITLE_SECRET);
    let old = env.claude_transcript("conv-old", "Old work");
    TestEnv::age_file(&old, 40);
    let rollout = env
        .root
        .join("home/.codex/sessions/2026/10/20/rollout-x.jsonl");
    std::fs::create_dir_all(rollout.parent().unwrap()).unwrap();
    std::fs::write(
        &rollout,
        format!(
            "{{\"type\":\"session_meta\",\"payload\":{{\"session_id\":\"thread-1\",\"cwd\":\"{}\"}}}}\n",
            env.work().display()
        ),
    )
    .unwrap();
    std::fs::write(
        env.root.join("home/.codex/session_index.jsonl"),
        r#"{"id":"thread-1","thread_name":"Codex thread","updated_at":"x"}"#,
    )
    .unwrap();
    env.start_daemon();

    wait_until("history imported", || env.sessions().len() == 3);
    let sessions = env.sessions();
    let recent = sessions
        .iter()
        .find(|session| session.agent_session_id.as_deref() == Some("conv-recent"))
        .unwrap();
    assert_eq!(recent.title.as_deref(), Some(TITLE_SECRET));
    assert_eq!(recent.status, Status::Inactive);
    assert_eq!(recent.origin, hq_protocol::Origin::History);
    assert_eq!(recent.name, "claude-convrece");
    assert!(
        sessions
            .iter()
            .any(|session| session.title.as_deref() == Some("Codex thread"))
    );

    // Imported history waits in `hq ls --all` until the owner adds it.
    let listed = String::from_utf8_lossy(&env.hq(&["ls"]).stdout).into_owned();
    assert!(listed.contains("The sidebar is empty"), "{listed}");
    assert!(env.hq(&["add", "claude-convrece"]).status.success());
    let listed = String::from_utf8_lossy(&env.hq(&["ls"]).stdout).into_owned();
    assert!(listed.contains(TITLE_SECRET), "{listed}");
    assert!(!listed.contains("Old work"), "{listed}");
    let everything = String::from_utf8_lossy(&env.hq(&["ls", "--all"]).stdout).into_owned();
    assert!(everything.contains("Old work"), "{everything}");

    assert!(
        !contains(&env.index_bytes(), TITLE_SECRET),
        "title stored in the index"
    );
    assert!(!contains(&env.index_bytes(), "PROMPT-TEXT"));
    assert!(!env.log().contains(TITLE_SECRET));
    assert!(env.log().contains("history import conversations=3 added=3"));
}

#[test]
fn hosted_conversation_is_not_imported_twice() {
    let mut env = TestEnv::new("dedupe");
    env.stub("claude", RECORDING_STUB);
    env.start_daemon();
    let hosted = env.create(Agent::Claude);
    // Claude writes its transcript under the id Headquarter chose.
    env.claude_transcript(&hosted.id, "Hosted title");
    assert!(matches!(
        env.connect().request(&Request::Stop {}),
        Response::Done
    ));
    env.daemons.pop().unwrap().wait().unwrap();

    env.start_daemon();
    wait_until("import ran", || env.log().contains("history import"));
    let sessions = env.sessions();
    assert_eq!(sessions.len(), 1, "{sessions:?}");
    assert_eq!(sessions[0].id, hosted.id);
    assert_eq!(sessions[0].origin, hq_protocol::Origin::Hosted);
    assert_eq!(sessions[0].title.as_deref(), Some("Hosted title"));
    assert!(
        sessions[0].in_sidebar,
        "the hosted row keeps its sidebar place"
    );
}

/// Appends the record Claude Code writes when it carries conversation `from` on under `to`.
fn continue_claude(env: &TestEnv, from: &str, to: &str) {
    let path = env
        .root
        .join("home/.claude/projects/-work")
        .join(format!("{from}.jsonl"));
    let mut file = std::fs::OpenOptions::new().append(true).open(path).unwrap();
    writeln!(
        file,
        r#"{{"type":"continued-in","sessionId":"{from}","continuedInSessionId":"{to}"}}"#
    )
    .unwrap();
}

fn kill_and_wait(env: &TestEnv, id: &str) {
    assert!(matches!(
        env.connect().request(&Request::Kill {
            session: id.to_owned()
        }),
        Response::Done
    ));
    wait_until("ended", || !env.session(id).live);
}

/// Claude Code can carry a resumed conversation on under a new id without telling the
/// host; the next resume takes the new one (fix-claude-conversations D1).
#[test]
fn a_resume_follows_the_conversation_claude_continued_in() {
    let mut env = TestEnv::new("continued");
    env.stub("claude", RECORDING_STUB);
    env.start_daemon();
    let session = env.create(Agent::Claude);
    kill_and_wait(&env, &session.id);
    env.claude_transcript(&session.id, "Before");
    env.claude_transcript("carried-on", "After");
    continue_claude(&env, &session.id, "carried-on");
    std::fs::write(env.root.join("stub-args.txt"), "").unwrap();

    assert!(matches!(
        env.connect().request(&Request::Resume {
            session: session.id.clone(),
            term: None,
            cwd: None,
        }),
        Response::Created { .. }
    ));
    wait_until("resumed the new id", || {
        std::fs::read_to_string(env.root.join("stub-args.txt"))
            .is_ok_and(|args| args.contains("--resume\ncarried-on"))
    });
    assert_eq!(
        env.session(&session.id).agent_session_id.as_deref(),
        Some("carried-on")
    );
    assert!(env.log().contains("conversation continued"));
}

/// A merge of two rows of one conversation never deletes the owner's row: the 2026-10-27
/// case, where the owner's named sidebar session was imported from history
/// (fix-claude-conversations D2).
#[test]
fn merges_keep_the_owners_rows_and_drop_only_unnamed_copies() {
    let mut env = TestEnv::new("merges");
    env.stub("claude", RECORDING_STUB);
    env.claude_transcript("copy-only", "An unnamed copy");
    env.claude_transcript("kept-copy", "A copy the owner added");
    let mut daemon = env.command();
    daemon.env("HQ_HISTORY_INTERVAL_SECS", "1");
    env.daemons.push(
        daemon
            .arg("daemon")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let socket = env.host_dir().join("agentd.sock");
    wait_until("host socket", || UnixStream::connect(&socket).is_ok());
    wait_until("imported", || {
        env.sessions()
            .iter()
            .filter(|row| row.origin == hq_protocol::Origin::History)
            .count()
            == 2
    });
    let row_of = |env: &TestEnv, conversation: &str| {
        env.sessions()
            .into_iter()
            .find(|row| {
                row.origin == hq_protocol::Origin::History
                    && row.agent_session_id.as_deref() == Some(conversation)
            })
            .map(|row| row.id)
    };
    let kept = row_of(&env, "kept-copy").unwrap();
    assert!(matches!(
        env.connect().request(&Request::Add {
            sessions: vec![kept.clone()]
        }),
        Response::Done
    ));
    assert!(env.log().contains(&format!("sidebar added ids={kept}")));

    let mine = env.create(Agent::Claude);
    assert!(matches!(
        env.connect().request(&Request::Rename {
            session: mine.id.clone(),
            name: "Mine".into()
        }),
        Response::Done
    ));
    env.claude_transcript(&mine.id, "Mine");
    continue_claude(&env, &mine.id, "copy-only");
    send_hook(
        &env,
        &mine.id,
        &mine.id,
        r#""hook_event_name":"SessionStart","source":"startup""#,
    );
    send_hook(
        &env,
        &mine.id,
        "copy-only",
        r#""hook_event_name":"UserPromptSubmit""#,
    );
    wait_until("continued", || {
        env.session(&mine.id).agent_session_id.as_deref() == Some("copy-only")
    });
    let after = env.session(&mine.id);
    assert!(
        after.in_sidebar && after.owner_named,
        "the owner's row stays"
    );
    assert_eq!(row_of(&env, "copy-only"), None, "the unnamed copy goes");

    let other = env.create(Agent::Claude);
    env.claude_transcript(&other.id, "Other");
    continue_claude(&env, &other.id, "kept-copy");
    send_hook(
        &env,
        &other.id,
        &other.id,
        r#""hook_event_name":"SessionStart","source":"startup""#,
    );
    send_hook(
        &env,
        &other.id,
        "kept-copy",
        r#""hook_event_name":"UserPromptSubmit""#,
    );
    wait_until("continued", || {
        env.session(&other.id).agent_session_id.as_deref() == Some("kept-copy")
    });
    assert_eq!(
        row_of(&env, "kept-copy").as_deref(),
        Some(kept.as_str()),
        "a copy in the sidebar stays"
    );
    assert!(env.log().contains("kept both rows of one conversation"));

    assert!(matches!(
        env.connect().request(&Request::Remove {
            sessions: vec![kept.clone()]
        }),
        Response::Done
    ));
    assert!(env.log().contains(&format!("sidebar removed ids={kept}")));
}

/// Lists the conversation named in `$STUB_ARGS.background` as running in Claude Code's
/// background daemon.
const CLAUDE_IN_BACKGROUND: &str = r#"if [ "$1" = "agents" ]; then
  if [ -e "$STUB_ARGS.background" ]; then
    printf '[{"pid":4242,"cwd":"%s","kind":"background","id":"bg42","sessionId":"%s","status":"idle"}]\n' "$WORK" "$(cat "$STUB_ARGS.background")"
  else
    echo '[]'
  fi
  exit 0
fi
if [ "$1" = "stop" ]; then
  printf 'stop %s\n' "$2" >> "$STUB_ARGS"
  [ "$2" = "bg42" ] && rm -f "$STUB_ARGS.background"
  exit 0
fi
printf '%s\n' "$@" >> "$STUB_ARGS"
sleep 30
"#;

/// Claude Code refuses to resume a conversation its daemon runs; the host says so instead
/// of starting an agent that exits at once (fix-claude-conversations D3).
#[test]
fn a_conversation_running_in_claudes_background_is_not_resumed() {
    let mut env = TestEnv::new("background");
    env.stub("claude", CLAUDE_IN_BACKGROUND);
    env.start_daemon();
    let session = env.create(Agent::Claude);
    kill_and_wait(&env, &session.id);
    env.claude_transcript(&session.id, "Running elsewhere");
    std::fs::write(env.root.join("stub-args.txt.background"), &session.id).unwrap();
    std::fs::write(env.root.join("stub-args.txt"), "").unwrap();

    match env.connect().request(&Request::Resume {
        session: session.id.clone(),
        term: None,
        cwd: None,
    }) {
        Response::Error { code, message, .. } => {
            assert_eq!(code, ErrorCode::RunningInBackground);
            assert!(message.contains("4242"), "{message}");
        }
        other => panic!("unexpected {other:?}"),
    }
    std::thread::sleep(Duration::from_millis(300));
    assert!(
        !std::fs::read_to_string(env.root.join("stub-args.txt"))
            .unwrap()
            .contains("--resume"),
        "no agent started"
    );
}

/// Bring into Headquarter stops the background copy by the id `claude stop` takes, then
/// resumes the conversation here (fix-claude-conversations D3).
#[test]
fn a_background_conversation_is_brought_into_headquarter() {
    let mut env = TestEnv::new("bringin");
    env.stub("claude", CLAUDE_IN_BACKGROUND);
    env.start_daemon();
    let session = env.create(Agent::Claude);
    kill_and_wait(&env, &session.id);
    env.claude_transcript(&session.id, "Running elsewhere");
    std::fs::write(env.root.join("stub-args.txt.background"), &session.id).unwrap();
    std::fs::write(env.root.join("stub-args.txt"), "").unwrap();

    match env.connect().request(&Request::BringIn {
        session: session.id.clone(),
        term: None,
    }) {
        Response::Created { session: created } => assert_eq!(created.id, session.id),
        other => panic!("unexpected {other:?}"),
    }
    wait_until("resumed", || {
        std::fs::read_to_string(env.root.join("stub-args.txt"))
            .is_ok_and(|args| args.contains(&format!("--resume\n{}", session.id)))
    });
    let args = std::fs::read_to_string(env.root.join("stub-args.txt")).unwrap();
    assert!(
        args.starts_with("stop bg42\n"),
        "stopped by the background id first: {args:?}"
    );
}

#[test]
fn an_outside_copy_is_never_linked_to_a_live_row() {
    let mut env = TestEnv::new("live-outside-copy");
    env.stub(
        "claude",
        r#"if [ "$1" = agents ]; then
        if [ -f "$STUB_ARGS.copies" ]; then cat "$STUB_ARGS.copies"; else echo '[]'; fi
        exit 0
    fi
    sleep 30"#,
    );
    env.start_daemon();
    let row = env.create(Agent::Claude);
    let listing = serde_json::json!([
        {"pid":1,"kind":"interactive","sessionId":row.id,"cwd":"/synthetic","status":"busy"},
        {"pid":1,"kind":"interactive","sessionId":"scan-witness","cwd":"/synthetic","status":"idle"}
    ]);
    std::fs::write(env.root.join("stub-args.txt.copies"), listing.to_string()).unwrap();
    wait_until("both copies scanned", || {
        env.all_sessions()
            .iter()
            .any(|entry| entry.agent_session_id.as_deref() == Some("scan-witness"))
    });
    assert!(env.session(&row.id).external.is_none());
    assert!(
        !env.log()
            .contains(&format!("outside link session={}", row.id))
    );
}

#[test]
fn outside_sessions_are_linked_and_block_resume() {
    let mut env = TestEnv::new("outside");
    env.stub("claude", CLAUDE_WITH_OUTSIDE);
    env.claude_transcript("conv-outside", "Open elsewhere");
    let mut daemon = env.command();
    daemon.env("WORK", env.work());
    env.daemons.push(
        daemon
            .arg("daemon")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let socket = env.host_dir().join("agentd.sock");
    wait_until("host socket", || UnixStream::connect(&socket).is_ok());

    wait_until("outside sessions seen", || {
        let sessions = env.all_sessions();
        sessions.iter().any(|session| {
            session.agent_session_id.as_deref() == Some("conv-outside")
                && session.external.is_some()
        }) && sessions
            .iter()
            .any(|session| session.agent_session_id.as_deref() == Some("conv-unknown"))
    });
    let sessions = env.all_sessions();
    let linked = sessions
        .iter()
        .find(|session| session.agent_session_id.as_deref() == Some("conv-outside"))
        .unwrap();
    let external = linked.external.as_ref().unwrap();
    assert_eq!(external.pid, Some(1));
    assert_eq!(external.status, Some(Status::Working));
    let unlinked = sessions
        .iter()
        .find(|session| {
            session.origin == hq_protocol::Origin::External
                && session.agent_session_id.as_deref() == Some("conv-unknown")
        })
        .unwrap();
    assert_eq!(
        unlinked.external.as_ref().unwrap().status,
        Some(Status::NeedsYou)
    );

    match env.connect().request(&Request::Resume {
        session: linked.id.clone(),
        term: None,
        cwd: None,
    }) {
        Response::Error { code, message } => {
            assert_eq!(code, ErrorCode::ExternalLive);
            assert!(message.contains("pid 1"), "{message}");
        }
        other => panic!("unexpected {other:?}"),
    }
    let everything = String::from_utf8_lossy(&env.hq(&["ls", "--all"]).stdout).into_owned();
    assert!(everything.contains("working · external 1"), "{everything}");
    assert!(
        everything.contains("needs you · external 1"),
        "its own line keeps the outside status: {everything}"
    );
    assert!(
        !everything.contains("1 needs you"),
        "it is not counted as needing the owner here: {everything}"
    );

    // Only an outside session with a known conversation can join the sidebar.
    let refused = env.hq(&["add", &unlinked.id]);
    assert!(!refused.status.success());
    assert!(
        String::from_utf8_lossy(&refused.stderr).contains("no known conversation"),
        "{refused:?}"
    );
    assert!(env.hq(&["add", &linked.id]).status.success());
    let listed = String::from_utf8_lossy(&env.hq(&["ls"]).stdout).into_owned();
    assert!(listed.contains("working · external 1"), "{listed}");
    assert!(!listed.contains("needs you"), "{listed}");
}

#[test]
fn clients_hear_outside_agents_come_and_go() {
    let mut env = TestEnv::new("outgo");
    env.stub("claude", CLAUDE_OUTSIDE_COMING_AND_GOING);
    let mut daemon = env.command();
    daemon.env("WORK", env.work());
    env.daemons.push(
        daemon
            .arg("daemon")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let socket = env.host_dir().join("agentd.sock");
    wait_until("host socket", || UnixStream::connect(&socket).is_ok());
    let mut app = env.connect();
    assert!(matches!(
        app.request(&Request::Subscribe { usage: false }),
        Response::Done
    ));
    let flag = env.root.join("stub-args.txt.outside");
    let entry = |session: &SessionInfo| {
        session.origin == hq_protocol::Origin::External
            && session.agent_session_id.as_deref() == Some("conv-unknown")
    };

    // Started after the app listed the sessions: reported without a new list.
    std::fs::write(&flag, "").unwrap();
    let appeared = loop {
        match app.next_response() {
            Response::SessionChanged { session } if entry(&session) => break session,
            _ => continue,
        }
    };
    assert!(appeared.offered);

    // Exited: reported once more as no longer offered.
    std::fs::remove_file(&flag).unwrap();
    let gone = loop {
        match app.next_response() {
            Response::SessionChanged { session } if entry(&session) => break session,
            _ => continue,
        }
    };
    assert_eq!(gone.id, appeared.id);
    assert!(!gone.offered);
}

#[test]
fn a_sessions_shell_runs_beside_it_and_ends_with_it() {
    let mut env = TestEnv::new("shell");
    env.stub("claude", INTERACTIVE_STUB);
    let mut daemon = env.command();
    env.daemons.push(
        daemon
            .env("SHELL", "/bin/sh")
            .env_remove("LANG")
            .env_remove("LC_ALL")
            .env_remove("LC_CTYPE")
            .arg("daemon")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let socket = env.host_dir().join("agentd.sock");
    wait_until("host socket", || UnixStream::connect(&socket).is_ok());
    let session = env.create(Agent::Claude);
    let attach_shell = |env: &TestEnv| {
        let mut shell = env.connect();
        match shell.request(&Request::AttachShell {
            session: session.id.clone(),
            cols: 80,
            rows: 24,
        }) {
            Response::Attached { session: info } => assert_eq!(info.id, session.id),
            other => panic!("unexpected attach-shell answer {other:?}"),
        }
        shell
    };
    let ended = |shell: &mut Conn| loop {
        if let Response::Ended { .. } = shell.next_response() {
            break;
        }
    };

    // The stub asks a question first; the shell must leave that status alone.
    env.wait_status(&session.id, Status::NeedsYou);

    // A shell in the session's folder, beside its agent.
    let mut shell = attach_shell(&env);
    shell.send_frame(&Frame::Input(b"echo shell-says-$((6*7)); pwd\n".to_vec()));
    let seen = shell.output_until("shell-says-42");
    let folder = env
        .work()
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    if !seen.contains(&folder) {
        shell.output_until(&folder);
    }
    assert_eq!(
        env.session(&session.id).status,
        Status::NeedsYou,
        "the shell does not change the session's status"
    );

    // Programs in the shell are told links they mark up open.
    shell.send_frame(&Frame::Input(b"echo links-$FORCE_HYPERLINK\n".to_vec()));
    shell.output_until("links-1");
    // And read text as UTF-8, as agents do.
    if cfg!(target_os = "macos") {
        shell.send_frame(&Frame::Input(b"echo ctype-$LC_CTYPE\n".to_vec()));
        shell.output_until("ctype-en_US.UTF-8");
    }

    // Attaching again reaches the same shell.
    shell.send_frame(&Frame::Input(b"export MARK=kept\n".to_vec()));
    drop(shell);
    let mut again = attach_shell(&env);
    again.send_frame(&Frame::Input(b"echo mark-$MARK\n".to_vec()));
    again.output_until("mark-kept");

    // Closing the shell ends it.
    assert!(matches!(
        env.connect().request(&Request::CloseShell {
            session: session.id.clone()
        }),
        Response::Done
    ));
    ended(&mut again);

    // Taking the session out of the sidebar ends its shell too.
    let mut fresh = attach_shell(&env);
    fresh.send_frame(&Frame::Input(b"echo mark-${MARK:-none}\n".to_vec()));
    fresh.output_until("mark-none");
    assert!(matches!(
        env.connect().request(&Request::Remove {
            sessions: vec![session.id.clone()]
        }),
        Response::Done
    ));
    ended(&mut fresh);
}

impl TestEnv {
    fn settings(&self, text: &str) {
        let path = self.root.join("config/headquarter/config.toml");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    /// Starts the host with only system folders on its `PATH`, as a desktop launcher
    /// would.
    fn start_daemon_without_path(&mut self) {
        let child = self
            .command()
            .env("PATH", "/usr/bin:/bin")
            .arg("daemon")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        self.daemons.push(child);
        let socket = self.host_dir().join("agentd.sock");
        wait_until("host socket", || UnixStream::connect(&socket).is_ok());
    }

    fn try_create(&self, agent: Agent) -> Response {
        self.connect().request(&Request::New {
            agent,
            cwd: self.work().to_string_lossy().into_owned(),
            args: vec![],
            term: None,
            name: None,
            group: None,
        })
    }

    fn home_executable(&self, relative: &str, script: &str) {
        let path = self.root.join("home").join(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, format!("#!/bin/sh\n{script}")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
}

#[test]
fn agents_are_found_without_the_shell_path() {
    let mut env = TestEnv::new("discover");
    env.home_executable(".local/bin/agy", INTERACTIVE_STUB);
    env.start_daemon_without_path();
    assert!(matches!(
        env.try_create(Agent::Agy),
        Response::Created { .. }
    ));

    match env.try_create(Agent::Codex) {
        Response::Error { code, message } => {
            assert_eq!(code, ErrorCode::AgentNotFound);
            assert!(message.contains("Searched:"), "{message}");
            assert!(message.contains("/usr/bin"), "{message}");
        }
        other => panic!("unexpected {other:?}"),
    }
}

#[test]
fn settings_turn_agents_off_and_errors_keep_listing() {
    let mut env = TestEnv::new("settings");
    env.stub("agy", INTERACTIVE_STUB);
    env.settings("[agents.agy]\nenabled = false\n");
    env.start_daemon();
    match env.try_create(Agent::Agy) {
        Response::Error { code, message } => {
            assert_eq!(code, ErrorCode::AgentDisabled);
            assert!(message.contains("turned off"), "{message}");
        }
        other => panic!("unexpected {other:?}"),
    }

    env.settings("[discovery]\nlogin_shell = 0\n");
    match env.try_create(Agent::Agy) {
        Response::Error { code, message } => {
            assert_eq!(code, ErrorCode::Settings);
            assert!(message.contains("config.toml:2:"), "{message}");
        }
        other => panic!("unexpected {other:?}"),
    }
    assert!(env.sessions().is_empty(), "listing still works");
    let listed = env.hq(&["ls"]);
    assert!(listed.status.success());
    assert!(String::from_utf8_lossy(&listed.stderr).contains("settings error"));

    // Fixed while the host runs.
    env.settings("[discovery]\nlogin_shell = false\n");
    assert!(matches!(
        env.try_create(Agent::Agy),
        Response::Created { .. }
    ));
}

#[test]
fn agents_report_and_retired_window_setting() {
    let mut env = TestEnv::new("report");
    env.home_executable(
        ".local/bin/claude",
        "if [ \"$1\" = --version ]; then echo '9.9.9 (Claude Code)'; fi\n",
    );
    // A stand-in for a system-wide folder such as Homebrew's.
    let system = env.root.join("system");
    std::fs::create_dir_all(&system).unwrap();
    let gemini = system.join("gemini");
    std::fs::write(&gemini, "#!/bin/sh\necho 0.60.0\n").unwrap();
    std::fs::set_permissions(&gemini, std::fs::Permissions::from_mode(0o755)).unwrap();
    let output = env
        .command()
        .env("PATH", "/usr/bin:/bin")
        .env("HQ_SYSTEM_BIN_DIRS", &system)
        .args(["agents", "--json"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let agent = |id: &str| {
        report["agents"]
            .as_array()
            .unwrap()
            .iter()
            .find(|agent| agent["id"] == id)
            .unwrap()
            .clone()
    };
    let claude = agent("claude");
    assert_eq!(claude["installed"], true);
    assert_eq!(claude["hostable"], true);
    assert_eq!(claude["version"], "9.9.9 (Claude Code)");
    assert!(
        claude["used"]
            .as_str()
            .unwrap()
            .ends_with("home/.local/bin/claude")
    );
    assert_eq!(agent("opencode")["installed"], false);
    assert_eq!(
        agent("gemini")["version"],
        "0.60.0",
        "found in the system folder"
    );
    assert_eq!(agent("codex")["installed"], false);
    for folder in [".codex", ".gemini"] {
        assert!(
            !env.root.join("home").join(folder).exists(),
            "an agent installed on this machine ran and wrote {folder}"
        );
    }
    assert_eq!(report["login_shell_path"], "unavailable");
    assert!(report["platform"]["os"].is_string());

    // The old display window loads with a warning and no longer hides anything.
    env.settings("[sidebar]\nhistory_days = 7\n");
    let transcript = env.claude_transcript("conv-tenday", "Ten days ago");
    TestEnv::age_file(&transcript, 10);
    env.start_daemon();
    wait_until("history imported", || env.sessions().len() == 1);
    let listed = env.hq(&["ls", "--all"]);
    assert!(listed.status.success(), "{listed:?}");
    assert!(String::from_utf8_lossy(&listed.stdout).contains("Ten days ago"));
    let warning = String::from_utf8_lossy(&listed.stderr).into_owned();
    assert!(warning.contains("config.toml:2:"), "{warning}");
    assert!(warning.contains("no longer has an effect"), "{warning}");
}

/// A change made in the instant a client subscribes comes after the answer to `Subscribe`,
/// never before it.
#[test]
fn a_change_never_overtakes_the_answer_to_subscribe() {
    let mut env = TestEnv::new("suborder");
    env.start_daemon();
    let Response::GroupCreated { group } = env.connect().request(&Request::NewGroup {
        name: Some("Busy".into()),
        session: None,
    }) else {
        panic!("group not created");
    };

    // Other clients change the group without a pause while new ones subscribe.
    let subscribed = AtomicBool::new(false);
    let deadline = Instant::now() + WAIT;
    let overtaken = std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                let mut client = env.connect();
                let mut collapsed = false;
                while !subscribed.load(Ordering::Relaxed) && Instant::now() < deadline {
                    collapsed = !collapsed;
                    client.request(&Request::CollapseGroup {
                        group: group.id,
                        collapsed,
                    });
                }
            });
        }
        let overtaken = (0..1000)
            .filter(|_| {
                let mut client = env.connect();
                let first = client.request(&Request::Subscribe { usage: false });
                client.close();
                !matches!(first, Response::Done)
            })
            .count();
        subscribed.store(true, Ordering::Relaxed);
        overtaken
    });
    assert_eq!(overtaken, 0, "of 1000 answers");
}

/// Sidebar membership and the owner's groups: kept by the host across restarts,
/// validated, and announced to subscribers.
#[test]
fn sidebar_membership_and_groups() {
    let mut env = TestEnv::new("sidebar");
    env.stub("agy", INTERACTIVE_STUB);
    env.claude_transcript("conv-past", "Past work");
    env.start_daemon();
    wait_until("history imported", || env.sessions().len() == 1);
    let past = env.sessions().remove(0);
    assert!(!past.in_sidebar, "history waits to be added");

    let hosted = env.create(Agent::Agy);
    assert!(hosted.in_sidebar, "sessions started here join on their own");

    let mut subscriber = env.connect();
    assert!(matches!(
        subscriber.request(&Request::Subscribe { usage: false }),
        Response::Done
    ));

    // One unknown reference: nothing changes, and the error names it.
    let refused = env.hq(&["add", "claude-convpast", "no-such-session"]);
    assert!(!refused.status.success());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("no-such-session"));
    assert!(!env.session(&past.id).in_sidebar);

    // Several at once, including one already in the sidebar.
    assert!(
        env.hq(&["add", "claude-convpast", "agy-1"])
            .status
            .success()
    );
    assert!(env.session(&past.id).in_sidebar);
    let changed = loop {
        match subscriber.next_response() {
            Response::SessionChanged { session } if session.id == past.id => break session,
            _ => continue,
        }
    };
    assert!(changed.in_sidebar);

    // Groups: default names, validation, order, collapse, membership, announcements.
    let first = match env.connect().request(&Request::NewGroup {
        name: None,
        session: Some(past.id.clone()),
    }) {
        Response::GroupCreated { group } => group,
        other => panic!("unexpected new group answer {other:?}"),
    };
    assert_eq!(first.name, "New Group #1");
    assert_eq!(env.session(&past.id).group, Some(first.id));
    let announced = loop {
        match subscriber.next_response() {
            Response::GroupsChanged { groups } => break groups,
            _ => continue,
        }
    };
    assert_eq!(announced, std::slice::from_ref(&first));
    match env.connect().request(&Request::NewGroup {
        name: Some("x".repeat(61)),
        session: None,
    }) {
        Response::Error { code, message } => {
            assert_eq!(code, ErrorCode::BadRequest);
            assert!(message.contains("at most 60"), "{message}");
        }
        other => panic!("unexpected {other:?}"),
    }
    let docs = match env.connect().request(&Request::NewGroup {
        name: None,
        session: None,
    }) {
        Response::GroupCreated { group } => group,
        other => panic!("unexpected new group answer {other:?}"),
    };
    assert_eq!(docs.name, "New Group #2");
    for request in [
        Request::RenameGroup {
            group: docs.id,
            name: "  Docs ".into(),
        },
        Request::MoveGroup {
            group: docs.id,
            before: Some(first.id),
        },
        Request::CollapseGroup {
            group: first.id,
            collapsed: true,
        },
        Request::SetGroupColor {
            group: docs.id,
            color: Some("green".into()),
        },
        Request::SetGroupColor {
            group: first.id,
            color: None,
        },
        Request::SetGroup {
            session: hosted.id.clone(),
            group: Some(docs.id),
        },
    ] {
        assert!(
            matches!(env.connect().request(&request), Response::Done),
            "{request:?}"
        );
    }
    let known = env.all_sessions().len();
    for request in [
        Request::RenameGroup {
            group: 999,
            name: "Gone".into(),
        },
        Request::SetGroup {
            session: hosted.id.clone(),
            group: Some(999),
        },
        Request::New {
            agent: Agent::Agy,
            cwd: env.work().to_string_lossy().into_owned(),
            args: vec![],
            term: None,
            name: None,
            group: Some(999),
        },
    ] {
        match env.connect().request(&request) {
            Response::Error { code, .. } => assert_eq!(code, ErrorCode::NotFound, "{request:?}"),
            other => panic!("unexpected {other:?}"),
        }
    }
    assert_eq!(
        env.all_sessions().len(),
        known,
        "the refused start recorded nothing"
    );
    match env.connect().request(&Request::SetGroupColor {
        group: docs.id,
        color: Some("ultraviolet".into()),
    }) {
        Response::Error { code, message } => {
            assert_eq!(code, ErrorCode::BadRequest);
            assert!(message.contains("ultraviolet"), "{message}");
        }
        other => panic!("unexpected {other:?}"),
    }
    let listed = match env.connect().request(&Request::List {}) {
        Response::Sessions { groups, .. } => groups,
        other => panic!("unexpected {other:?}"),
    };
    let colors: Vec<(i64, Option<String>)> = listed
        .iter()
        .map(|group| (group.id, group.color.clone()))
        .collect();
    assert!(
        colors.contains(&(docs.id, Some("green".into()))) && colors.contains(&(first.id, None)),
        "picked and automatic colours are kept: {colors:?}"
    );

    // Seen clears "done, not read yet" and nothing else.
    let mut viewer = env.connect();
    assert!(matches!(
        viewer.request(&Request::Attach {
            session: hosted.id.clone(),
            cols: 80,
            rows: 24
        }),
        Response::Attached { .. }
    ));
    viewer.output_until("stub-ready");
    env.wait_status(&hosted.id, Status::NeedsYou);
    assert!(matches!(
        env.connect().request(&Request::Seen {
            session: hosted.id.clone()
        }),
        Response::Done
    ));
    assert_eq!(env.session(&hosted.id).status, Status::NeedsYou);
    viewer.send_frame(&Frame::Input(b"yes\n".to_vec()));
    env.wait_status(&hosted.id, Status::DoneUnread);
    let finished_at = env.session(&hosted.id).last_activity_at;
    std::thread::sleep(Duration::from_millis(20));
    assert!(matches!(
        env.connect().request(&Request::Seen {
            session: hosted.id.clone()
        }),
        Response::Done
    ));
    env.wait_status(&hosted.id, Status::Done);
    assert_eq!(
        env.session(&hosted.id).last_activity_at,
        finished_at,
        "reading a finished session keeps its age"
    );

    // Membership and folders survive a restart; removing keeps the session.
    drop(viewer);
    assert!(env.hq(&["stop", "--yes"]).status.success());
    wait_until("host gone", || {
        UnixStream::connect(env.host_dir().join("agentd.sock")).is_err()
    });
    env.start_daemon();
    assert!(env.session(&past.id).in_sidebar);
    assert!(env.session(&hosted.id).in_sidebar);
    match env.connect().request(&Request::List {}) {
        Response::Sessions { groups, .. } => {
            let kept: Vec<(&str, bool)> = groups
                .iter()
                .map(|group| (group.name.as_str(), group.collapsed))
                .collect();
            assert_eq!(kept, [("Docs", false), ("New Group #1", true)]);
        }
        other => panic!("unexpected list answer {other:?}"),
    }
    assert_eq!(env.session(&hosted.id).group, Some(docs.id));
    let listed = String::from_utf8_lossy(&env.hq(&["ls"]).stdout).into_owned();
    let docs_at = listed.find("Docs  1").expect(&listed);
    let first_at = listed.find("New Group #1  1  (collapsed)").expect(&listed);
    assert!(docs_at < first_at, "{listed}");

    assert!(matches!(
        env.connect()
            .request(&Request::DeleteGroup { group: docs.id }),
        Response::Done
    ));
    let ungrouped = env.session(&hosted.id);
    assert_eq!(
        ungrouped.group, None,
        "deleting a group ungroups its sessions"
    );
    assert!(ungrouped.in_sidebar);
    assert!(env.hq(&["remove", "claude-convpast"]).status.success());
    assert!(!env.session(&past.id).in_sidebar);
    assert_eq!(
        env.session(&past.id).group,
        None,
        "leaving the sidebar leaves the group"
    );
    let everything = String::from_utf8_lossy(&env.hq(&["ls", "--all"]).stdout).into_owned();
    assert!(everything.contains("  claude-convpast"), "{everything}");
    assert!(everything.contains("* agy-1"), "{everything}");
}

/// Codex usage is read on request and while a client shows usage, never otherwise;
/// a failed read keeps the last numbers with the reason.
/// Claude Code that answers `/usage` with a screen like 2.1.306's, and asks the folder
/// trust question instead while `$STUB_ARGS.trust` exists or in a folder holding
/// `.untrusted`.
const CLAUDE_USAGE_SCREEN_STUB: &str = r#"case "$1 $2" in
  "auth status") echo '{"loggedIn":true,"authMethod":"claude.ai","subscriptionType":"max"}'; exit 0 ;;
  "agents "*) echo '[]'; exit 0 ;;
esac
printf '%s\n' "$@" >> "$STUB_ARGS"
if [ -e "$STUB_ARGS.trust" ] || [ -e .untrusted ]; then
  printf 'Quick safety check\r\nYes, I trust this folder\r\n'
  sleep 30
  exit 0
fi
printf '\033]7501;state=idle\007'
while read line; do
  case "$line" in
    */usage*)
      printf 'Current session\r\n\342\226\210\342\226\210 15%%used\r\nResets 11:30am (Asia/Jakarta)\r\n'
      printf 'Current week (all models)\r\n\342\226\210\342\226\210 26%%used\r\nResets Oct 24 at 3pm (Asia/Jakarta)\r\n'
      printf 'Current week (Fable)\r\n\342\226\210 3%%used\r\n'
      sleep 30 ;;
  esac
done
"#;

/// Starts a host with a short usage interval and one Claude session, so a folder Claude
/// was used in is known, then watches usage until Claude's changes as `done` says.
fn watch_claude_usage(
    env: &mut TestEnv,
    done: impl Fn(&hq_protocol::AgentUsage) -> bool,
) -> hq_protocol::AgentUsage {
    watch_claude_usage_after(env, |_| {}, done)
}

/// As `watch_claude_usage`, running `setup` after the first session starts and before
/// usage is watched.
fn watch_claude_usage_after(
    env: &mut TestEnv,
    setup: impl FnOnce(&TestEnv),
    done: impl Fn(&hq_protocol::AgentUsage) -> bool,
) -> hq_protocol::AgentUsage {
    // Codex and agy usage are read too: without stubs the host would find and start
    // the machine's own, with this test's home.
    env.stub("codex", "exit 1");
    env.stub("agy", "exit 1");
    let mut daemon = env.command();
    daemon.env("HQ_USAGE_INTERVAL_SECS", "1");
    env.daemons.push(
        daemon
            .arg("daemon")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let socket = env.host_dir().join("agentd.sock");
    wait_until("host socket", || UnixStream::connect(&socket).is_ok());
    env.create(Agent::Claude);
    setup(env);
    let mut watcher = env.connect();
    assert!(matches!(
        watcher.request(&Request::Subscribe { usage: true }),
        Response::Done
    ));
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        assert!(
            Instant::now() < deadline,
            "no such Claude usage: {}",
            env.log()
        );
        if let Response::UsageChanged { agents } = watcher.next_response()
            && let Some(claude) = agents.iter().find(|usage| usage.agent == Agent::Claude)
            && done(claude)
        {
            return claude.clone();
        }
    }
}

#[test]
fn claude_usage_comes_from_its_own_usage_screen() {
    let mut env = TestEnv::new("usagescreen");
    env.stub("claude", CLAUDE_USAGE_SCREEN_STUB);
    let claude = watch_claude_usage(&mut env, |usage| !usage.windows.is_empty());
    let used: Vec<(Option<u64>, f64, Option<&str>)> = claude
        .windows
        .iter()
        .map(|window| (window.minutes, window.used_percent, window.model.as_deref()))
        .collect();
    assert_eq!(
        used,
        [
            (Some(300), 15.0, None),
            (Some(10_080), 26.0, None),
            (Some(10_080), 3.0, Some("Fable"))
        ]
    );
    assert_eq!(claude.problem, None);
    let args = std::fs::read_to_string(env.root.join("stub-args.txt")).unwrap();
    assert!(
        args.contains("--setting-sources\nproject,local\n"),
        "the owner's user settings stay out: {args}"
    );
    assert!(env.log().contains("source=usage-screen ok=true"));
}

#[test]
fn a_folder_trust_question_stops_the_usage_read_unanswered() {
    let mut env = TestEnv::new("usagetrust");
    env.stub("claude", CLAUDE_USAGE_SCREEN_STUB);
    std::fs::write(env.root.join("stub-args.txt.trust"), "").unwrap();
    let claude = watch_claude_usage(&mut env, |usage| {
        usage
            .problem
            .as_deref()
            .is_some_and(|problem| problem.contains("trust"))
    });
    assert!(claude.windows.is_empty());
    assert!(env.log().contains("source=usage-screen ok=false"));
}

/// The owner's newest Claude session runs in a folder Claude Code does not keep trusted
/// (the home folder); the read uses an older one Claude trusts (fix-claude-usage-folder).
#[test]
fn the_usage_read_skips_a_folder_claude_does_not_trust() {
    let mut env = TestEnv::new("usagehome");
    env.stub("claude", CLAUDE_USAGE_SCREEN_STUB);
    let untrusted = env.root.join("homefolder");
    std::fs::create_dir_all(&untrusted).unwrap();
    std::fs::write(untrusted.join(".untrusted"), "").unwrap();
    let untrusted = untrusted.canonicalize().unwrap();
    let record = serde_json::json!({ "projects": {
        env.work().to_string_lossy(): { "hasTrustDialogAccepted": true },
        untrusted.to_string_lossy(): { "hasTrustDialogAccepted": false },
    }});
    std::fs::write(env.root.join("home/.claude.json"), record.to_string()).unwrap();
    let claude = watch_claude_usage_after(
        &mut env,
        |env| {
            std::thread::sleep(Duration::from_millis(1100));
            match env.connect().request(&Request::New {
                agent: Agent::Claude,
                cwd: untrusted.to_string_lossy().into_owned(),
                args: vec![],
                term: None,
                name: None,
                group: None,
            }) {
                Response::Created { .. } => {}
                other => panic!("unexpected create answer {other:?}"),
            }
        },
        |usage| {
            !usage.windows.is_empty()
                || usage
                    .problem
                    .as_deref()
                    .is_some_and(|problem| problem.contains("trust"))
        },
    );
    assert_eq!(claude.problem, None, "{}", env.log());
    assert!(!claude.windows.is_empty());
}

/// A refresh right after a failed read reads again instead of keeping the failure
/// (fix-claude-usage-folder D2).
#[test]
fn a_refresh_after_a_failed_usage_read_reads_again() {
    let mut env = TestEnv::new("usageretry");
    env.stub("claude", CLAUDE_USAGE_SCREEN_STUB);
    let flag = env.root.join("stub-args.txt.trust");
    std::fs::write(&flag, "").unwrap();
    watch_claude_usage(&mut env, |usage| {
        usage
            .problem
            .as_deref()
            .is_some_and(|problem| problem.contains("trust"))
    });
    std::fs::remove_file(&flag).unwrap();
    let mut conn = env.connect();
    assert!(matches!(
        conn.request(&Request::RefreshUsage {}),
        Response::Done
    ));
    let claude = match conn.request(&Request::Usage {}) {
        Response::Usage { agents } => agents
            .into_iter()
            .find(|usage| usage.agent == Agent::Claude)
            .unwrap(),
        other => panic!("unexpected usage answer {other:?}"),
    };
    assert_eq!(claude.problem, None, "{}", env.log());
    assert!(!claude.windows.is_empty());
}

#[test]
fn a_codex_turn_ending_reads_codex_usage_again() {
    let mut env = TestEnv::new("codexturn");
    env.stub("agy", "exit 1");
    env.stub(
        "codex",
        &CODEX_USAGE_STUB.replace(
            r#"[ "$1" = app-server ] || { sleep 30; exit 0; }"#,
            r#"if [ "$1" != app-server ]; then
  printf 'stub-ready\n'
  read line
  printf '\033]7501;state=working\007'
  sleep 0.3
  printf '\033]7501;state=done\007'
  sleep 30
  exit 0
fi"#,
        ),
    );
    let starts = |env: &TestEnv| {
        std::fs::read_to_string(env.root.join("stub-args.txt")).map_or(0, |text| {
            text.lines().filter(|line| *line == "started").count()
        })
    };
    // A long interval, so only the turn's end can start the second read.
    let mut daemon = env.command();
    daemon.env("HQ_USAGE_INTERVAL_SECS", "600");
    env.daemons.push(
        daemon
            .arg("daemon")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let socket = env.host_dir().join("agentd.sock");
    wait_until("host socket", || UnixStream::connect(&socket).is_ok());
    let session = env.create(Agent::Codex);
    let mut watcher = env.connect();
    assert!(matches!(
        watcher.request(&Request::Subscribe { usage: true }),
        Response::Done
    ));
    wait_until("first read", || starts(&env) == 1);
    let mut viewer = env.connect();
    assert!(matches!(
        viewer.request(&Request::Attach {
            session: session.id.clone(),
            cols: 80,
            rows: 24
        }),
        Response::Attached { .. }
    ));
    viewer.output_until("stub-ready");
    viewer.send_frame(&Frame::Input(b"go\n".to_vec()));
    let deadline = Instant::now() + Duration::from_secs(20);
    while starts(&env) < 2 {
        assert!(
            Instant::now() < deadline,
            "no read after the turn: {}",
            env.log()
        );
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// agy's own headless `/usage`, read on refresh in a folder of Headquarter's, gives a
/// window per pool of models.
#[test]
fn agy_usage_comes_from_its_own_usage_command() {
    let mut env = TestEnv::new("agyusage");
    env.stub(
        "agy",
        r#"[ "$1 $2" = "usage --json" ] || { sleep 30; exit 0; }
pwd >> "$STUB_ARGS"
echo '{"conversation_id":"","status":"SUCCESS","num_turns":0,"command":{"name":"usage","data":{"groups":[{"name":"Gemini Models","buckets":[{"id":"gemini-5h","window":"5h","remaining_fraction":0.58,"reset_time":"2100-01-01T00:00:00Z"},{"id":"gemini-weekly","window":"weekly","remaining_fraction":0.9,"reset_time":"2100-01-02T00:00:00Z"}]}]}}}'
"#,
    );
    env.stub("codex", "exit 1");
    env.stub("claude", "exit 1");
    let mut daemon = env.command();
    daemon.env("HQ_USAGE_INTERVAL_SECS", "1");
    env.daemons.push(
        daemon
            .arg("daemon")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let socket = env.host_dir().join("agentd.sock");
    wait_until("host socket", || UnixStream::connect(&socket).is_ok());

    let mut conn = env.connect();
    assert!(matches!(
        conn.request(&Request::RefreshUsage {}),
        Response::Done
    ));
    let agy = match conn.request(&Request::Usage {}) {
        Response::Usage { agents } => agents
            .into_iter()
            .find(|usage| usage.agent == Agent::Agy)
            .expect("agy is listed"),
        other => panic!("unexpected answer {other:?}"),
    };
    let windows: Vec<(Option<u64>, i64, Option<&str>)> = agy
        .windows
        .iter()
        .map(|window| {
            (
                window.minutes,
                window.used_percent.round() as i64,
                window.model.as_deref(),
            )
        })
        .collect();
    assert_eq!(
        windows,
        vec![
            (Some(300), 42, Some("Gemini")),
            (Some(10_080), 10, Some("Gemini"))
        ]
    );
    assert_eq!(agy.problem, None);
    let ran_in = std::fs::read_to_string(env.root.join("stub-args.txt")).unwrap();
    assert!(
        ran_in.trim_end().ends_with("quota/agy-workspace"),
        "agy runs in Headquarter's own folder: {ran_in}"
    );
}

/// Refresh answers once the readings are taken, so the details can show "Refreshing"
/// until then and the new numbers right after.
#[test]
fn refresh_answers_after_the_new_reading() {
    let mut env = TestEnv::new("refresh");
    env.stub("agy", "exit 1");
    // Codex takes a second to answer, with the percentage the test sets.
    env.stub(
        "codex",
        &CODEX_USAGE_STUB.replace(
            r#"*rateLimits*) echo '{"id":2,"result":{"rateLimits":{"primary":{"usedPercent":42,"#,
            r#"*rateLimits*) sleep 1; echo '{"id":2,"result":{"rateLimits":{"primary":{"usedPercent":'"$(cat "$STUB_ARGS.percent" 2>/dev/null || echo 42)"',"#,
        ),
    );
    env.stub("claude", "exit 1");
    let mut daemon = env.command();
    daemon.env("HQ_USAGE_INTERVAL_SECS", "1");
    env.daemons.push(
        daemon
            .arg("daemon")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let socket = env.host_dir().join("agentd.sock");
    wait_until("host socket", || UnixStream::connect(&socket).is_ok());
    let codex_percent = |conn: &mut Conn| match conn.request(&Request::Usage {}) {
        Response::Usage { agents } => agents
            .iter()
            .find(|usage| usage.agent == Agent::Codex)
            .and_then(|usage| usage.windows.first())
            .map(|window| window.used_percent),
        other => panic!("unexpected answer {other:?}"),
    };

    let mut conn = env.connect();
    assert_eq!(codex_percent(&mut conn), Some(42.0));
    std::fs::write(env.root.join("stub-args.txt.percent"), "77").unwrap();
    // Past the refresh floor, which follows the one-second interval here.
    std::thread::sleep(Duration::from_millis(1_100));
    assert!(matches!(
        conn.request(&Request::RefreshUsage {}),
        Response::Done
    ));
    assert_eq!(codex_percent(&mut conn), Some(77.0));
}

#[test]
fn usage_is_read_only_when_someone_looks() {
    let mut env = TestEnv::new("usage");
    env.stub("codex", CODEX_USAGE_STUB);
    env.stub("agy", "exit 1");
    env.stub(
        "claude",
        r#"case "$1 $2" in
  "auth status") echo '{"loggedIn":true,"authMethod":"claude.ai","apiProvider":"firstParty","email":"someone@example.com","subscriptionType":"max"}' ;;
  "agents "*) echo '[]' ;;
esac
"#,
    );
    let starts = |env: &TestEnv| {
        std::fs::read_to_string(env.root.join("stub-args.txt")).map_or(0, |text| {
            text.lines().filter(|line| *line == "started").count()
        })
    };
    let mut daemon = env.command();
    daemon.env("HQ_USAGE_INTERVAL_SECS", "1");
    env.daemons.push(
        daemon
            .arg("daemon")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let socket = env.host_dir().join("agentd.sock");
    wait_until("host socket", || UnixStream::connect(&socket).is_ok());

    // A subscriber that did not ask for usage starts nothing.
    let mut plain = env.connect();
    assert!(matches!(
        plain.request(&Request::Subscribe { usage: false }),
        Response::Done
    ));
    std::thread::sleep(Duration::from_secs(3));
    assert_eq!(starts(&env), 0, "nobody looks at usage");

    let listed = env.hq(&["usage"]);
    assert!(listed.status.success(), "{listed:?}");
    let text = String::from_utf8_lossy(&listed.stdout).into_owned();
    assert!(text.contains("codex   5h     42%"), "{text}");
    assert!(text.contains("claude  not available"), "{text}");
    assert!(text.contains("        Plus plan\n"), "{text}");
    assert!(!text.contains("as of"), "no reading age: {text}");
    assert!(text.contains("        Max plan\n"), "{text}");
    assert!(!text.contains("someone@example.com"), "{text}");
    assert!(text.contains("agy     not available"), "{text}");
    assert_eq!(starts(&env), 1);

    let mut watcher = env.connect();
    assert!(matches!(
        watcher.request(&Request::Subscribe { usage: true }),
        Response::Done
    ));
    let codex = |agents: &[hq_protocol::AgentUsage]| {
        agents
            .iter()
            .find(|usage| usage.agent == Agent::Codex)
            .cloned()
            .unwrap()
    };
    // Claude's hidden read also announces usage; wait for Codex's second read.
    let read = loop {
        if let Response::UsageChanged { agents } = watcher.next_response()
            && starts(&env) >= 2
        {
            break codex(&agents);
        }
    };
    assert_eq!(read.windows[0].used_percent, 42.0);
    assert_eq!(
        read.account,
        Some(hq_protocol::Account::Subscription {
            plan: Some("plus".into())
        })
    );
    assert!(starts(&env) >= 2, "read again while watched");

    std::fs::write(env.root.join("stub-args.txt.fail"), "").unwrap();
    let failed = loop {
        if let Response::UsageChanged { agents } = watcher.next_response() {
            let usage = codex(&agents);
            if usage.problem.is_some() {
                break usage;
            }
        }
    };
    assert_eq!(
        failed.windows[0].used_percent, 42.0,
        "the last numbers stay"
    );
    assert!(failed.read_at.is_some());

    watcher.close();
    // At most a read already under way finishes after the client leaves.
    std::thread::sleep(Duration::from_millis(2_500));
    let settled = starts(&env);
    std::thread::sleep(Duration::from_secs(3));
    assert_eq!(starts(&env), settled, "no reads once nobody watches");
    let mut plain_saw_usage = false;
    while let Ok(frame) = plain.frames.try_recv() {
        if let Frame::Control(bytes) = frame {
            plain_saw_usage |= matches!(Response::parse(&bytes), Ok(Response::UsageChanged { .. }));
        }
    }
    assert!(!plain_saw_usage, "usage goes only to those who asked");
}

/// The pairing code with the host's addresses replaced by loopback. When many test programs
/// open ports at once, macOS's firewall holds connections over the network's address for
/// seconds. It leaves loopback alone.
fn on_loopback(code: &str) -> String {
    let mut code = hq_remote::PairingCode::parse(code).unwrap();
    let port = code
        .addrs
        .iter()
        .find(|addr| addr.is_ipv4())
        .expect("the host has an IPv4 address")
        .port();
    code.addrs = vec![(std::net::Ipv4Addr::LOCALHOST, port).into()];
    code.format()
}

/// A phone for remote control tests: an iroh endpoint with its own key and no relays,
/// speaking the host's frames over one stream (add-remote-gateway).
struct Phone {
    runtime: tokio::runtime::Runtime,
    endpoint: iroh::Endpoint,
    connection: Option<iroh::endpoint::Connection>,
    send: Option<iroh::endpoint::SendStream>,
    recv: Option<iroh::endpoint::RecvStream>,
    /// The gateway's welcome on the current connection, once received.
    welcome: Option<Response>,
    /// `InUse` notices, set aside so they are never taken for an answer.
    in_use: VecDeque<Holder>,
    /// `LastDevice` updates, set aside so they are never taken for an answer.
    last_device: VecDeque<bool>,
    /// What it pairs as: a phone, or a desktop app (add-remote-desktop-client).
    kind: DeviceKind,
}

impl Phone {
    /// A desktop app on another computer, pairing as one.
    fn desktop() -> Phone {
        let mut desktop = Phone::new();
        desktop.kind = DeviceKind::Desktop;
        desktop
    }

    /// Opens another stream on the current connection, as a desktop app does for each
    /// terminal and action.
    fn open_stream(&mut self) -> (iroh::endpoint::SendStream, iroh::endpoint::RecvStream) {
        let connection = self.connection.as_ref().unwrap().clone();
        self.runtime
            .block_on(async { connection.open_bi().await })
            .unwrap()
    }

    /// The next response on `stream`, skipping in-use notices; `None` once closed.
    fn next_on(
        &mut self,
        stream: &mut (iroh::endpoint::SendStream, iroh::endpoint::RecvStream),
    ) -> Option<Response> {
        self.runtime.block_on(async {
            loop {
                let frame = tokio::time::timeout(WAIT, hq_remote::read_frame(&mut stream.1))
                    .await
                    .expect("a frame in time")
                    .ok()??;
                if let Frame::Control(bytes) = frame {
                    match Response::parse(&bytes).unwrap() {
                        Response::InUse { .. }
                        | Response::RemoteWelcome { .. }
                        | Response::LastDevice { .. } => continue,
                        response => return Some(response),
                    }
                }
            }
        })
    }

    /// Sends `request` on a stream of its own and reads its answer; `None` once closed.
    fn on_stream(
        &mut self,
        stream: &mut (iroh::endpoint::SendStream, iroh::endpoint::RecvStream),
        request: &Request,
    ) -> Option<Response> {
        self.runtime.block_on(async {
            hq_remote::write_frame(&mut stream.0, &Frame::request(request))
                .await
                .ok()?;
            loop {
                let frame = tokio::time::timeout(WAIT, hq_remote::read_frame(&mut stream.1))
                    .await
                    .expect("a frame in time")
                    .ok()??;
                if let Frame::Control(bytes) = frame {
                    match Response::parse(&bytes).unwrap() {
                        Response::InUse { .. }
                        | Response::RemoteWelcome { .. }
                        | Response::LastDevice { .. } => continue,
                        response => return Some(response),
                    }
                }
            }
        })
    }

    fn new() -> Phone {
        Phone::with_key(iroh::SecretKey::generate())
    }

    fn with_key(key: iroh::SecretKey) -> Phone {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let endpoint = runtime
            .block_on(hq_remote::bind(key, &hq_remote::Relays::Disabled, &[]))
            .unwrap();
        Phone {
            runtime,
            endpoint,
            connection: None,
            send: None,
            recv: None,
            welcome: None,
            in_use: VecDeque::new(),
            last_device: VecDeque::new(),
            kind: DeviceKind::Phone,
        }
    }

    fn connect(&mut self, code: &str) {
        let code = hq_remote::PairingCode::parse(&on_loopback(code)).unwrap();
        let (connection, send, recv) = self.runtime.block_on(async {
            let connection =
                tokio::time::timeout(WAIT, self.endpoint.connect(code.addr(), hq_remote::ALPN))
                    .await
                    .expect("connected in time")
                    .expect("connected");
            let (send, recv) = connection.open_bi().await.unwrap();
            (connection, send, recv)
        });
        self.connection = Some(connection);
        self.send = Some(send);
        self.recv = Some(recv);
        self.welcome = None;
    }

    fn send(&mut self, frame: &Frame) {
        let send = self.send.as_mut().unwrap();
        self.runtime
            .block_on(hq_remote::write_frame(send, frame))
            .unwrap();
    }

    fn request(&mut self, request: &Request) {
        self.send(&Frame::request(request));
    }

    /// The next frame, or `None` once the host closed the connection.
    fn next(&mut self) -> Option<Frame> {
        let recv = self.recv.as_mut().unwrap();
        self.runtime.block_on(async {
            match tokio::time::timeout(WAIT, hq_remote::read_frame(recv)).await {
                Ok(Ok(frame)) => frame,
                Ok(Err(_)) => None,
                Err(_) => panic!("no frame in time"),
            }
        })
    }

    /// The next response. The gateway's welcome is kept aside in `welcome`.
    fn next_response(&mut self) -> Option<Response> {
        loop {
            match self.next()? {
                Frame::Control(bytes) => match Response::parse(&bytes).unwrap() {
                    welcome @ Response::RemoteWelcome { .. } => self.welcome = Some(welcome),
                    Response::InUse { holder } => self.in_use.push_back(holder),
                    Response::LastDevice { here } => self.last_device.push_back(here),
                    response => return Some(response),
                },
                _ => continue,
            }
        }
    }

    fn output_until(&mut self, needle: &str) -> String {
        let mut seen = String::new();
        while !seen.contains(needle) {
            match self.next() {
                Some(Frame::Output(bytes)) => seen.push_str(&String::from_utf8_lossy(&bytes)),
                Some(Frame::Control(bytes)) => {
                    if let Ok(Response::InUse { holder }) = Response::parse(&bytes) {
                        self.in_use.push_back(holder);
                    }
                }
                Some(_) => {}
                None => panic!("closed before `{needle}`; got {seen:?}"),
            }
        }
        seen
    }

    /// Waits for the host to say `expected` is in use, passing earlier notices.
    fn in_use_until(&mut self, expected: &Holder) {
        loop {
            if let Some(at) = self.in_use.iter().position(|holder| holder == expected) {
                self.in_use.drain(..=at);
                return;
            }
            match self.next() {
                Some(Frame::Control(bytes)) => match Response::parse(&bytes) {
                    Ok(Response::InUse { holder }) => self.in_use.push_back(holder),
                    Ok(Response::LastDevice { here }) => self.last_device.push_back(here),
                    _ => {}
                },
                Some(_) => {}
                None => panic!(
                    "closed before {expected:?} was in use; got {:?}",
                    self.in_use
                ),
            }
        }
    }

    /// Waits for the host to report `LastDevice { here: expected }`, passing earlier notices.
    fn last_device_until(&mut self, expected: bool) {
        loop {
            if let Some(at) = self.last_device.iter().position(|here| *here == expected) {
                self.last_device.drain(..=at);
                return;
            }
            match self.next() {
                Some(Frame::Control(bytes)) => match Response::parse(&bytes) {
                    Ok(Response::LastDevice { here }) => self.last_device.push_back(here),
                    Ok(Response::InUse { holder }) => self.in_use.push_back(holder),
                    _ => {}
                },
                Some(_) => {}
                None => panic!(
                    "closed before last_device={expected}; got {:?}",
                    self.last_device
                ),
            }
        }
    }

    fn pair(&mut self, code: &str, name: &str) -> Option<Response> {
        self.connect(code);
        let secret = hq_remote::PairingCode::parse(code).unwrap().secret;
        self.request(&Request::Pair {
            secret,
            name: name.to_owned(),
            kind: self.kind,
        });
        self.next_response()
    }
}

impl TestEnv {
    /// Shows a pairing code, which starts remote control, on a connection kept to hear
    /// when it is used.
    fn remote_on_and_pair(&self) -> (Conn, String) {
        let mut shower = self.connect();
        let code = match shower.request(&Request::RemotePair {}) {
            Response::RemotePairing { code, .. } => code,
            other => panic!("no code: {other:?}"),
        };
        (shower, on_loopback(&code))
    }
}

#[test]
fn a_paired_phone_follows_types_and_is_held_to_the_allow_list() {
    let mut env = TestEnv::new("remote");
    env.stub("agy", INTERACTIVE_STUB);
    env.start_daemon();
    let session = env.create(Agent::Agy);
    let (mut shower, code) = env.remote_on_and_pair();

    let mut phone = Phone::new();
    assert!(matches!(
        phone.pair(&code, "Test Phone"),
        Some(Response::Paired { .. })
    ));
    assert!(matches!(
        shower.next_response(),
        Response::RemotePairUsed { device, .. } if device == "Test Phone"
    ));

    phone.request(&Request::Hello {
        protocol: PROTOCOL_VERSION,
    });
    assert!(matches!(
        phone.next_response(),
        Some(Response::Welcome { .. })
    ));
    phone.request(&Request::List {});
    match phone.next_response() {
        Some(Response::Sessions { sessions, .. }) => {
            assert!(sessions.iter().any(|listed| listed.id == session.id));
        }
        other => panic!("unexpected list answer {other:?}"),
    }
    phone.request(&Request::Attach {
        session: session.id.clone(),
        cols: 54,
        rows: 40,
    });
    assert!(matches!(
        phone.next_response(),
        Some(Response::Attached { .. })
    ));
    phone.output_until("stub-ready");
    phone.send(&Frame::Input(b"from-the-phone\n".to_vec()));
    phone.output_until("got:from-the-phone");
    phone.in_use_until(&Holder::Here);

    // The desktop takes the session, then the phone takes it back: each names the other,
    // the phone by the name the computer paired it with (fix-terminal-in-use-elsewhere).
    let mut desktop = env.connect();
    assert!(matches!(
        desktop.request(&Request::Attach {
            session: session.id.clone(),
            cols: 160,
            rows: 45,
        }),
        Response::Attached { .. }
    ));
    desktop.in_use_until(&Holder::Here);
    phone.in_use_until(&Holder::Computer);
    phone.send(&Frame::Input(b"back\n".to_vec()));
    phone.in_use_until(&Holder::Here);
    desktop.in_use_until(&Holder::Phone {
        name: "Test Phone".into(),
    });

    // Refused, and the connection carries on.
    for refused in [
        Request::New {
            agent: Agent::Agy,
            cwd: "/".into(),
            args: vec![],
            term: None,
            name: None,
            group: None,
        },
        Request::Rename {
            session: session.id.clone(),
            name: "renamed".into(),
        },
        Request::Stop {},
        Request::RemotePair {},
        Request::Device {
            name: "MacBook".into(),
            id: None,
            kind: DeviceKind::Phone,
        },
    ] {
        phone.request(&refused);
        match phone.next_response() {
            Some(Response::Error { code, .. }) => assert_eq!(code, ErrorCode::NotAllowed),
            other => panic!("{refused:?} was not refused: {other:?}"),
        }
    }
    assert_ne!(env.session(&session.id).name, "renamed");
    // Naming itself changed nothing: the desktop still hears the paired name, and the
    // session list names the phone while it has the session (refine-in-use-elsewhere D2).
    let mut follower = env.connect();
    assert!(matches!(
        follower.request(&Request::Subscribe { usage: false }),
        Response::Done
    ));
    let phone_named = |follower: &mut Conn, expected: Option<&str>| loop {
        match follower.next_response() {
            Response::SessionChanged { session: changed }
                if changed.id == session.id && changed.phone.as_deref() == expected =>
            {
                break;
            }
            _ => continue,
        }
    };
    desktop.send(&Request::Focus {});
    desktop.in_use_until(&Holder::Here);
    phone_named(&mut follower, None);
    phone.send(&Frame::Input(b"again\n".to_vec()));
    desktop.in_use_until(&Holder::Phone {
        name: "Test Phone".into(),
    });
    phone_named(&mut follower, Some("Test Phone"));
    assert_eq!(
        env.session(&session.id).phone.as_deref(),
        Some("Test Phone"),
        "listed too"
    );

    let mut local = env.connect();
    match local.request(&Request::RemoteDevices {}) {
        Response::RemoteDevices { devices } => {
            assert_eq!(devices.len(), 1);
            assert_eq!(devices[0].name, "Test Phone");
            assert!(devices[0].connected && devices[0].last_seen_at.is_some());
        }
        other => panic!("unexpected devices answer {other:?}"),
    }

    // The log names the phone, never what it typed or the code.
    let log = env.log();
    assert!(log.contains("remote paired device=Test Phone"), "{log}");
    assert!(log.contains("remote connected device=Test Phone"), "{log}");
    assert!(log.contains("remote refused request=new"), "{log}");
    assert!(!log.contains("from-the-phone"), "{log}");
    let secret = hq_remote::PairingCode::parse(&code).unwrap().secret;
    assert!(!log.contains(&secret), "{log}");

    // Removed: cut off at once, refused afterwards. Another phone stays paired, so remote
    // control keeps running to refuse it (it stops with the last phone).
    let mut other_shower = env.connect();
    let other_code = match other_shower.request(&Request::RemotePair {}) {
        Response::RemotePairing { code, .. } => code,
        other => panic!("no code: {other:?}"),
    };
    assert!(matches!(
        Phone::new().pair(&other_code, "Other Phone"),
        Some(Response::Paired { .. })
    ));
    assert!(matches!(
        local.request(&Request::RemoteRemove {
            device: "test phone".into()
        }),
        Response::Done
    ));
    while phone.next().is_some() {}
    let key = phone.endpoint.secret_key().clone();
    drop(phone);
    let mut again = Phone::with_key(key);
    again.connect(&code);
    again.request(&Request::Hello {
        protocol: PROTOCOL_VERSION,
    });
    match again.next_response() {
        Some(Response::Error { code, .. }) => assert_eq!(code, ErrorCode::NotAllowed),
        other => panic!("a removed phone got {other:?}"),
    }
    assert_eq!(again.next(), None, "and is closed");
}

/// A paired desktop does what the local app does, except stop the host or let more devices
/// in, on several streams of one connection (add-remote-desktop-client D1-D3).
#[test]
fn a_paired_desktop_works_on_several_streams_within_its_allow_list() {
    let mut env = TestEnv::new("desktop");
    env.stub("agy", INTERACTIVE_STUB);
    env.start_daemon();
    let (mut shower, code) = env.remote_on_and_pair();
    let mut desktop = Phone::desktop();
    assert!(matches!(
        desktop.pair(&code, "Studio PC"),
        Some(Response::Paired { .. })
    ));
    assert!(matches!(
        shower.next_response(),
        Response::RemotePairUsed { device, .. } if device == "Studio PC"
    ));
    match env.connect().request(&Request::RemoteDevices {}) {
        Response::RemoteDevices { devices } => {
            assert_eq!(devices.len(), 1);
            assert_eq!(devices[0].kind, DeviceKind::Desktop);
        }
        other => panic!("unexpected devices answer {other:?}"),
    }

    let hello = Request::Hello {
        protocol: PROTOCOL_VERSION,
    };
    let mut feed = desktop.open_stream();
    let mut action = desktop.open_stream();
    for stream in [&mut feed, &mut action] {
        assert!(matches!(
            desktop.on_stream(stream, &hello),
            Some(Response::Welcome { .. })
        ));
    }
    let cwd = env.work().to_string_lossy().into_owned();
    let created = desktop.on_stream(
        &mut action,
        &Request::New {
            agent: Agent::Agy,
            cwd,
            args: vec![],
            term: None,
            name: None,
            group: None,
        },
    );
    let Some(Response::Created { session }) = created else {
        panic!("a desktop starts sessions: {created:?}");
    };
    match desktop.on_stream(&mut feed, &Request::List {}) {
        Some(Response::Sessions { sessions, .. }) => {
            assert!(sessions.iter().any(|listed| listed.id == session.id));
        }
        other => panic!("unexpected list answer {other:?}"),
    }
    assert!(matches!(
        desktop.on_stream(
            &mut action,
            &Request::Rename {
                session: session.id.clone(),
                name: "renamed from the PC".into(),
            }
        ),
        Some(Response::Done)
    ));
    for refused in [
        Request::Stop {},
        Request::RemotePair {},
        Request::RemoteDevices {},
    ] {
        match desktop.on_stream(&mut action, &refused) {
            Some(Response::Error { code, .. }) => assert_eq!(code, ErrorCode::NotAllowed),
            other => panic!("{refused:?} from a desktop got {other:?}"),
        }
    }
    assert!(
        matches!(
            desktop.on_stream(&mut feed, &Request::List {}),
            Some(Response::Sessions { .. })
        ),
        "still connected, and the host still runs"
    );

    // With the session open on the desktop, the computer's clients see it is in use on the
    // desktop, and the desktop's own feed does not show itself as having it elsewhere.
    let mut follower = desktop.open_stream();
    for request in [&hello, &Request::Subscribe { usage: false }] {
        assert!(desktop.on_stream(&mut follower, request).is_some());
    }
    let mut terminal = desktop.open_stream();
    assert!(matches!(
        desktop.on_stream(&mut terminal, &hello),
        Some(Response::Welcome { .. })
    ));
    assert!(matches!(
        desktop.on_stream(
            &mut terminal,
            &Request::Attach {
                session: session.id.clone(),
                cols: 100,
                rows: 30,
            }
        ),
        Some(Response::Attached { .. })
    ));
    let deadline = Instant::now() + WAIT;
    while env.session(&session.id).phone.as_deref() != Some("Studio PC") {
        assert!(Instant::now() < deadline, "the computer names the desktop");
        std::thread::sleep(Duration::from_millis(20));
    }
    loop {
        match desktop.next_on(&mut follower) {
            Some(Response::SessionChanged { session: changed }) if changed.id == session.id => {
                assert_eq!(changed.phone, None, "its own change names no device");
                break;
            }
            Some(_) => continue,
            None => panic!("the desktop's feed closed"),
        }
    }
    match desktop.on_stream(&mut feed, &Request::List {}) {
        Some(Response::Sessions { sessions, .. }) => {
            let listed = sessions.iter().find(|listed| listed.id == session.id);
            assert_eq!(listed.unwrap().phone, None, "nor does its list");
        }
        other => panic!("unexpected list answer {other:?}"),
    }

    // The first stream ending leaves the others working.
    desktop.request(&Request::Hello {
        protocol: PROTOCOL_VERSION,
    });
    assert!(matches!(
        desktop.next_response(),
        Some(Response::Welcome { .. })
    ));
    let first = desktop.send.as_mut().unwrap();
    first.finish().unwrap();
    while desktop.next().is_some() {}
    assert!(matches!(
        desktop.on_stream(&mut feed, &Request::List {}),
        Some(Response::Sessions { .. })
    ));

    // Removing the desktop closes every stream.
    assert!(matches!(
        env.connect().request(&Request::RemoteRemove {
            device: "studio pc".into()
        }),
        Response::Done
    ));
    assert_eq!(desktop.on_stream(&mut feed, &Request::List {}), None);
    assert_eq!(desktop.on_stream(&mut action, &Request::List {}), None);
}

/// `hq-client` over a remote link, as the desktop app uses it for a paired host
/// (add-remote-desktop-client D4).
#[test]
fn the_client_works_over_a_remote_link_and_dials_again() {
    let mut env = TestEnv::new("link");
    env.stub("agy", INTERACTIVE_STUB);
    env.start_daemon();
    let (_shower, code) = env.remote_on_and_pair();
    let code = hq_remote::PairingCode::parse(&code).unwrap();
    let shared =
        hq_remote::client::ClientEndpoint::new(hq_remote::client::ClientKey::generate()).unwrap();
    let (link, welcome) = hq_client::Link::pair(&shared, &code, "Studio PC").unwrap();
    assert!(!welcome.host.is_empty());
    let host = hq_client::Host::Remote(link.clone());

    let (mut feed, _catalog) = hq_client::SessionFeed::open(&host, false).unwrap();
    let session = hq_client::create_session(&host, Agent::Agy, &env.work(), None).unwrap();
    loop {
        match feed.next_change().unwrap() {
            Some(hq_client::Change::Session(info)) if info.id == session.id => break,
            Some(_) => continue,
            None => panic!("the feed closed"),
        }
    }
    hq_client::rename(&host, &session.id, "from the PC").unwrap();
    let mut attached = hq_client::attach(&host, &session.id, 80, 24).unwrap();
    let mut seen = String::new();
    while !seen.contains("stub-ready") {
        match read_frame(&mut attached.reader).unwrap() {
            Some(Frame::Output(bytes)) => seen.push_str(&String::from_utf8_lossy(&bytes)),
            Some(_) => {}
            None => panic!("closed before the agent was ready: {seen:?}"),
        }
    }
    write_frame(
        &mut attached.writer,
        &Frame::Input(b"over-the-link\n".to_vec()),
    )
    .unwrap();
    while !seen.contains("got:over-the-link") {
        match read_frame(&mut attached.reader).unwrap() {
            Some(Frame::Output(bytes)) => seen.push_str(&String::from_utf8_lossy(&bytes)),
            Some(_) => {}
            None => panic!("closed before the echo: {seen:?}"),
        }
    }
    // An image from the PC, on a stream of its own: the path names the host's file
    // (add-image-upload D1, D7).
    let image = png(700_000);
    let mut reported = Vec::new();
    let path =
        hq_client::upload_image(&host, &session.id, &image, |sent| reported.push(sent)).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), image);
    assert!(
        path.starts_with(
            &env.host_dir()
                .join("images")
                .join(&session.id)
                .to_string_lossy()
                .into_owned()
        )
    );
    assert_eq!(reported.last(), Some(&700_000), "{reported:?}");
    assert!(reported.len() > 1, "progress in steps: {reported:?}");
    drop(attached);
    drop(feed);

    // After transport loss the sidebar and terminal can both be the first to redial.
    link.close();
    let connections = || {
        env.log()
            .lines()
            .filter(|line| line.contains("remote connected device=Studio PC "))
            .count()
    };
    let before = connections();
    let start = std::sync::Barrier::new(2);
    std::thread::scope(|scope| {
        for _ in 0..2 {
            scope.spawn(|| {
                start.wait();
                hq_client::usage(&host).unwrap();
            });
        }
    });
    assert!(link.connected());
    assert_eq!(connections(), before + 1);

    // Removed on the host: the link says the host no longer knows this computer.
    assert!(matches!(
        env.connect().request(&Request::RemoteRemove {
            device: "studio pc".into()
        }),
        Response::Done
    ));
    let deadline = Instant::now() + WAIT;
    let error = loop {
        match hq_client::usage(&host) {
            Err(error) => break error,
            Ok(_) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(50)),
            Ok(_) => panic!("still answered after removal"),
        }
    };
    let link_error = error.downcast_ref::<hq_client::LinkError>();
    assert!(
        matches!(
            link_error,
            Some(hq_client::LinkError::NotKnown | hq_client::LinkError::Unreachable(_))
        ),
        "{error:#}"
    );
}

#[test]
fn a_desktop_has_at_most_64_streams() {
    let mut env = TestEnv::new("streams");
    env.start_daemon();
    let (_shower, code) = env.remote_on_and_pair();
    let mut desktop = Phone::desktop();
    assert!(matches!(
        desktop.pair(&code, "Studio PC"),
        Some(Response::Paired { .. })
    ));
    let hello = Request::Hello {
        protocol: PROTOCOL_VERSION,
    };
    // The pairing stream is the first of 64.
    let mut open = Vec::new();
    for _ in 1..64 {
        let mut stream = desktop.open_stream();
        assert!(matches!(
            desktop.on_stream(&mut stream, &hello),
            Some(Response::Welcome { .. })
        ));
        open.push(stream);
    }
    let mut one_more = desktop.open_stream();
    match desktop.on_stream(&mut one_more, &hello) {
        Some(Response::Error { code, .. }) => assert_eq!(code, ErrorCode::NotAllowed),
        other => panic!("the 65th stream got {other:?}"),
    }
    assert!(matches!(
        desktop.on_stream(&mut open[0], &Request::List {}),
        Some(Response::Sessions { .. })
    ));
}

#[test]
fn a_desktop_lists_the_hosts_folders_and_a_phone_may_not() {
    let mut env = TestEnv::new("folders");
    env.start_daemon();
    let home = env.root.join("home");
    for folder in ["projects/web", "projects/api", ".hidden"] {
        std::fs::create_dir_all(home.join(folder)).unwrap();
    }
    let (_shower, code) = env.remote_on_and_pair();
    let mut desktop = Phone::desktop();
    assert!(matches!(
        desktop.pair(&code, "Studio PC"),
        Some(Response::Paired { .. })
    ));
    let mut stream = desktop.open_stream();
    desktop.on_stream(
        &mut stream,
        &Request::Hello {
            protocol: PROTOCOL_VERSION,
        },
    );
    match desktop.on_stream(
        &mut stream,
        &Request::ListFolder {
            path: String::new(),
        },
    ) {
        Some(Response::Folder {
            home: listed_home,
            folders,
            ..
        }) => {
            assert_eq!(Path::new(&listed_home), home);
            assert!(folders.contains(&"projects".to_owned()), "{folders:?}");
            assert!(
                !folders.iter().any(|name| name.starts_with('.')),
                "{folders:?}"
            );
        }
        other => panic!("unexpected folder answer {other:?}"),
    }
    match desktop.on_stream(
        &mut stream,
        &Request::ListFolder {
            path: "~/projects".into(),
        },
    ) {
        Some(Response::Folder { folders, .. }) => assert_eq!(folders, ["api", "web"]),
        other => panic!("unexpected folder answer {other:?}"),
    }
    match desktop.on_stream(
        &mut stream,
        &Request::ListFolder {
            path: "~/missing".into(),
        },
    ) {
        Some(Response::Error { code, .. }) => assert_eq!(code, ErrorCode::FolderNotFound),
        other => panic!("a missing folder got {other:?}"),
    }
    let mut found = Vec::new();
    let mut answer = desktop.on_stream(&mut stream, &Request::FindFolders {});
    loop {
        match answer {
            Some(Response::FoundFolders { folders, done }) => {
                found.extend(folders);
                if done {
                    break;
                }
            }
            other => panic!("unexpected find answer {other:?}"),
        }
        answer = desktop.runtime.block_on(async {
            let frame = tokio::time::timeout(WAIT, hq_remote::read_frame(&mut stream.1))
                .await
                .unwrap()
                .unwrap()?;
            match frame {
                Frame::Control(bytes) => Some(Response::parse(&bytes).unwrap()),
                _ => None,
            }
        });
    }
    let web = home.join("projects/web").display().to_string();
    assert!(found.contains(&web), "{found:?}");

    let (_shower, code) = env.remote_on_and_pair();
    let mut phone = Phone::new();
    assert!(matches!(
        phone.pair(&code, "Test Phone"),
        Some(Response::Paired { .. })
    ));
    phone.request(&Request::Hello {
        protocol: PROTOCOL_VERSION,
    });
    phone.next_response();
    phone.request(&Request::ListFolder {
        path: String::new(),
    });
    match phone.next_response() {
        Some(Response::Error { code, .. }) => assert_eq!(code, ErrorCode::NotAllowed),
        other => panic!("a phone got {other:?}"),
    }
}

#[test]
fn a_phone_is_welcomed_each_time_and_can_unpair_itself() {
    let mut env = TestEnv::new("welcome");
    env.start_daemon();
    let (mut shower, code) = env.remote_on_and_pair();
    let mut phone = Phone::new();
    assert!(matches!(
        phone.pair(&code, "Test Phone"),
        Some(Response::Paired { .. })
    ));
    shower.next_response();
    let welcomed = |phone: &Phone| match &phone.welcome {
        Some(Response::RemoteWelcome {
            host,
            relay,
            protocol,
            version,
        }) => {
            assert!(!host.is_empty());
            // Relays are off in tests.
            assert_eq!(relay, &None);
            assert_eq!(*protocol, PROTOCOL_VERSION);
            assert_eq!(version, env!("CARGO_PKG_VERSION"));
        }
        other => panic!("no welcome: {other:?}"),
    };
    phone.request(&Request::Hello {
        protocol: PROTOCOL_VERSION,
    });
    assert!(matches!(
        phone.next_response(),
        Some(Response::Welcome { .. })
    ));
    welcomed(&phone);

    // A paired phone coming back is welcomed before the host answers its hello.
    let key = phone.endpoint.secret_key().clone();
    drop(phone);
    let mut again = Phone::with_key(key);
    again.connect(&code);
    again.request(&Request::Hello {
        protocol: PROTOCOL_VERSION,
    });
    assert!(matches!(
        again.next_response(),
        Some(Response::Welcome { .. })
    ));
    welcomed(&again);

    // A local client cannot unpair anyone.
    let mut local = env.connect();
    match local.request(&Request::Unpair {}) {
        Response::Error { code, .. } => assert_eq!(code, ErrorCode::BadRequest),
        other => panic!("a local unpair got {other:?}"),
    }
    match local.request(&Request::RemoteDevices {}) {
        Response::RemoteDevices { devices } => assert_eq!(devices.len(), 1),
        other => panic!("unexpected devices answer {other:?}"),
    }

    // The phone removes itself: answered, closed, gone from the list.
    again.request(&Request::Unpair {});
    assert_eq!(again.next_response(), Some(Response::Unpaired));
    drop(again);
    wait_until("the phone forgotten", || {
        matches!(
            local.request(&Request::RemoteDevices {}),
            Response::RemoteDevices { devices } if devices.is_empty()
        )
    });
    let log = env.host_dir().join("agentd.log");
    wait_until("the unpair logged", || {
        std::fs::read_to_string(&log)
            .is_ok_and(|log| log.contains("remote unpaired device=Test Phone"))
    });
    local.close();
    shower.close();
}

/// The phone core's screen as text, one line per row.
fn screen_text(screen: &hq_mobile::Screen) -> String {
    screen
        .lines
        .iter()
        .map(|line| {
            line.iter()
                .map(|span| span.text.as_str())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn home_ids(home: &hq_mobile::Home) -> Vec<String> {
    home.alerts
        .iter()
        .chain(home.groups.iter().flat_map(|group| &group.rows))
        .chain(&home.ungrouped)
        .map(|row| row.id.clone())
        .collect()
}

/// A file as the phone app gives it to the core. A held one stops before its last byte until
/// it is let go.
struct Picked {
    name: Option<String>,
    announced: u64,
    bytes: Mutex<Vec<u8>>,
    held: Option<Mutex<Receiver<()>>>,
}

impl Picked {
    fn new(name: Option<&str>, bytes: Vec<u8>) -> Picked {
        Picked {
            name: name.map(str::to_owned),
            announced: bytes.len() as u64,
            bytes: Mutex::new(bytes),
            held: None,
        }
    }

    fn image(bytes: Vec<u8>) -> Arc<dyn hq_mobile::PickedFile> {
        Arc::new(Picked::new(None, bytes))
    }

    fn file(name: &str, bytes: &[u8]) -> Arc<dyn hq_mobile::PickedFile> {
        Arc::new(Picked::new(Some(name), bytes.to_vec()))
    }

    fn announcing(name: &str, bytes: &[u8], announced: u64) -> Arc<dyn hq_mobile::PickedFile> {
        Arc::new(Picked {
            announced,
            ..Picked::new(Some(name), bytes.to_vec())
        })
    }

    fn held(name: &str) -> (Arc<dyn hq_mobile::PickedFile>, mpsc::Sender<()>) {
        let (let_go, held) = mpsc::channel();
        let file = Picked {
            held: Some(Mutex::new(held)),
            ..Picked::new(Some(name), b"held".to_vec())
        };
        (Arc::new(file), let_go)
    }
}

impl hq_mobile::PickedFile for Picked {
    fn open(&self) -> Result<hq_mobile::PickedDetails, hq_mobile::FileError> {
        Ok(hq_mobile::PickedDetails {
            name: self.name.clone(),
            size: self.announced,
        })
    }

    fn read(&self, max: u32) -> Result<Vec<u8>, hq_mobile::FileError> {
        if let Some(held) = &self.held {
            let _ = held.lock().unwrap().recv();
        }
        let mut bytes = self.bytes.lock().unwrap();
        let length = bytes.len().min(max as usize);
        Ok(bytes.drain(..length).collect())
    }

    /// Waits for a read on its way, as the app's own does.
    fn finished(&self) {
        if let Some(held) = &self.held {
            drop(held.lock());
        }
    }
}

/// A paired phone core with `session` open and drawn.
fn phone_core_on(env: &TestEnv, session: &SessionInfo) -> Arc<hq_mobile::Phone> {
    let (_shower, code) = env.remote_on_and_pair();
    let folder = env.root.join("phone");
    std::fs::create_dir_all(&folder).unwrap();
    let phone = hq_mobile::Phone::new(
        hq_mobile::new_phone_key(),
        folder.to_string_lossy().into_owned(),
    )
    .unwrap();
    phone.pair(code, "Core Phone".into()).unwrap();
    wait_until("connected", || {
        phone.status() == hq_mobile::LinkStatus::Connected
    });
    phone.open_session(session.id.clone(), 200, 40).unwrap();
    wait_until("the agent's output", || shown(&phone, "stub-ready"));
    phone
}

fn shown(phone: &hq_mobile::Phone, needle: &str) -> bool {
    phone
        .screen()
        .is_some_and(|screen| screen_text(&screen).contains(needle))
}

/// What the stub's prompt received, once Enter ends the line.
fn received(phone: &hq_mobile::Phone) -> String {
    phone.send_key(hq_mobile::Key::Enter).unwrap();
    wait_until("the line", || shown(phone, "got:"));
    screen_text(&phone.screen().unwrap()).replace('\n', "")
}

/// Several files in one pick (send-files-from-phone D3, D5, D6): each under its own name, in
/// order, and one that cannot go does not hold back the others.
#[test]
fn a_pick_of_files_arrives_in_order_and_skips_what_cannot_go() {
    let mut env = TestEnv::new("pick");
    env.stub("agy", INTERACTIVE_STUB);
    env.start_daemon();
    let session = env.create(Agent::Agy);
    let phone = phone_core_on(&env, &session);

    let large = vec![7; 700_000];
    let report = phone
        .send_files(
            session.id.clone(),
            vec![
                Picked::file("Report Q4.pdf", &large),
                Picked::announcing("film.mp4", b"x", 100 * 1024 * 1024 + 1),
                Picked::announcing("grew.txt", b"longer than it said", 6),
                Picked::announcing("shrank.txt", b"short", 600),
                Picked::file("empty.txt", b""),
                Picked::image(png(300)),
            ],
        )
        .unwrap();
    assert_eq!((report.count, report.arrived), (6, 3), "{report:?}");
    assert_eq!(report.reason, None, "they failed for different reasons");
    assert!(!report.cancelled);

    let line = received(&phone);
    let at = |needle: &str| {
        line.find(needle)
            .unwrap_or_else(|| panic!("{needle}: {line}"))
    };
    assert!(at("/Report\\ Q4.pdf") < at("/empty.txt") && at("/empty.txt") < at(".png"));
    for missing in ["film", "grew", "shrank"] {
        assert!(!line.contains(missing), "{line}");
    }
    let folder = env.host_dir().join("files").join(&session.id);
    wait_until("no partial file left", || files_in(&folder).len() == 2);
    let saved: Vec<PathBuf> = files_in(&folder)
        .iter()
        .flat_map(|one| files_in(one))
        .collect();
    let pdf = saved
        .iter()
        .find(|path| path.ends_with("Report Q4.pdf"))
        .unwrap();
    assert_eq!(std::fs::read(pdf).unwrap(), large);
    assert_eq!(mode(pdf), 0o600);

    // One reason for all of them is told.
    let report = phone
        .send_files(
            session.id.clone(),
            vec![Picked::announcing("film.mp4", b"x", u64::MAX)],
        )
        .unwrap();
    assert_eq!(
        report.reason.as_deref(),
        Some("The file is larger than 100 MB")
    );

    // The log holds sizes and never a name; closing the session deletes its files.
    let log = env.log();
    let saved = format!("file saved session={} bytes=700000", session.id);
    assert!(log.contains(&saved), "{log}");
    assert!(
        !log.contains("Report") && !log.contains("empty.txt"),
        "{log}"
    );
    assert!(matches!(
        env.connect().request(&Request::Close {
            session: session.id.clone()
        }),
        Response::Done
    ));
    assert!(!folder.exists());
}

/// Leaving the session, or cancelling, drops the rest of a pick: nothing reaches the session
/// opened next (send-files-from-phone D5).
#[test]
fn leaving_a_session_drops_the_rest_of_its_pick() {
    let mut env = TestEnv::new("leave");
    env.stub("agy", INTERACTIVE_STUB);
    env.start_daemon();
    let session = env.create(Agent::Agy);
    let other = env.create(Agent::Agy);
    let phone = phone_core_on(&env, &session);

    let send = |files: Vec<Arc<dyn hq_mobile::PickedFile>>| {
        let (phone, id) = (Arc::clone(&phone), session.id.clone());
        std::thread::spawn(move || phone.send_files(id, files).unwrap())
    };
    let (held, let_go) = Picked::held("second.txt");
    let sending = send(vec![
        Picked::file("first.txt", b"1"),
        held,
        Picked::file("third.txt", b"3"),
    ]);
    wait_until("the second on its way", || {
        phone
            .sending()
            .is_some_and(|sending| (sending.index, sending.arrived) == (2, 1))
    });
    let busy = phone.send_files(session.id.clone(), vec![Picked::file("x", b"x")]);
    assert!(busy.is_err(), "one pick at a time");
    phone.close_terminal();
    phone.open_session(other.id.clone(), 200, 40).unwrap();
    let report = sending.join().unwrap();
    let _ = let_go.send(());
    assert_eq!((report.arrived, report.cancelled), (1, true), "{report:?}");
    assert!(phone.sending().is_none());
    wait_until("the other session", || shown(&phone, "stub-ready"));
    let line = received(&phone);
    assert!(!line.contains(".txt"), "{line}");

    // Cancelled while the session stays open: what arrived stays, the rest does not come.
    phone.open_session(session.id.clone(), 200, 40).unwrap();
    let (held, let_go) = Picked::held("fourth.txt");
    let sending = send(vec![held, Picked::file("fifth.txt", b"5")]);
    wait_until("the fourth on its way", || {
        phone.sending().is_some_and(|sending| sending.total > 0)
    });
    phone.cancel_sending();
    let report = sending.join().unwrap();
    let _ = let_go.send(());
    assert_eq!((report.arrived, report.cancelled), (0, true), "{report:?}");
    let line = received(&phone);
    assert!(line.contains("/first.txt"), "{line}");
    assert!(
        !line.contains("fourth") && !line.contains("fifth"),
        "{line}"
    );
    let folder = env.host_dir().join("files").join(&session.id);
    wait_until("no partial file left", || files_in(&folder).len() == 1);
}

/// A pick made while the phone was disconnected waits for the link, and one whose link is
/// lost midway stops there (send-files-from-phone D5).
#[test]
fn a_pick_waits_for_the_link_and_stops_when_it_is_lost() {
    let mut env = TestEnv::new("picklink");
    env.stub("agy", INTERACTIVE_STUB);
    env.start_daemon();
    let session = env.create(Agent::Agy);
    let phone = phone_core_on(&env, &session);
    let send = |files: Vec<Arc<dyn hq_mobile::PickedFile>>| {
        let (phone, id) = (Arc::clone(&phone), session.id.clone());
        std::thread::spawn(move || phone.send_files(id, files).unwrap())
    };

    // The owner was long in the picker: the phone had left.
    phone.disconnect();
    let sending = send(vec![
        Picked::file("late-1.txt", b"1"),
        Picked::file("late-2.txt", b"2"),
    ]);
    wait_until("the pick started", || phone.sending().is_some());
    phone.connect();
    let report = sending.join().unwrap();
    assert_eq!((report.count, report.arrived), (2, 2), "{report:?}");

    let (held, let_go) = Picked::held("lost.txt");
    let sending = send(vec![held, Picked::file("after.txt", b"5")]);
    wait_until("on its way", || {
        phone.sending().is_some_and(|sending| sending.total > 0)
    });
    phone.disconnect();
    let_go.send(()).unwrap();
    let _ = let_go.send(());
    let report = sending.join().unwrap();
    assert_eq!((report.arrived, report.cancelled), (0, false), "{report:?}");
    assert_eq!(report.reason, None);

    phone.connect();
    wait_until("reconnected", || shown(&phone, "stub-ready"));
    let line = received(&phone);
    assert!(
        line.contains("/late-1.txt") && line.contains("/late-2.txt"),
        "{line}"
    );
    assert!(
        !line.contains("lost.txt") && !line.contains("after.txt"),
        "{line}"
    );
}

#[test]
fn the_phone_core_pairs_mirrors_types_reconnects_and_unpairs() {
    use hq_mobile::{LinkStatus, Phone, RowStatus, new_phone_key};

    let mut env = TestEnv::new("core");
    env.stub("agy", INTERACTIVE_STUB);
    env.start_daemon();
    let session = env.create(Agent::Agy);
    let (mut shower, code) = env.remote_on_and_pair();
    let folder = env.root.join("phone");
    std::fs::create_dir_all(&folder).unwrap();
    let phone = Phone::new(new_phone_key(), folder.to_string_lossy().into_owned()).unwrap();
    assert_eq!(phone.status(), LinkStatus::NoComputer);

    let computer = phone.pair(code, "Core Phone".into()).unwrap();
    assert!(computer.selected && !computer.name.is_empty());
    assert!(matches!(
        shower.next_response(),
        Response::RemotePairUsed { device, .. } if device == "Core Phone"
    ));
    wait_until("connected", || phone.status() == LinkStatus::Connected);
    wait_until("the session mirrored", || {
        home_ids(&phone.home()).contains(&session.id)
    });
    // The stub asks for permission: an alert row, as on the desktop.
    wait_until("the alert", || {
        phone
            .home()
            .alerts
            .first()
            .is_some_and(|row| row.id == session.id && row.status == RowStatus::NeedsYou)
    });

    phone.open_session(session.id.clone(), 54, 40).unwrap();
    let screen_has = |needle: &str| {
        phone
            .screen()
            .is_some_and(|screen| screen_text(&screen).contains(needle))
    };
    wait_until("the agent's output", || screen_has("stub-ready"));
    // Typed live, a misspelling corrected with Backspace, then sent with the key row's Enter
    // (refine-phone-typing-and-links D6).
    phone.edit(0, "from-the-coer".into()).unwrap();
    phone.edit(2, "re".into()).unwrap();
    phone.send_key(hq_mobile::Key::Enter).unwrap();
    wait_until("the typed line", || screen_has("got:from-the-core"));
    assert_eq!(phone.screen().unwrap().cols, 54);

    // An image, on a second stream while the session stays open: saved on the computer and
    // its path pasted into the session (add-image-upload D5, D9).
    let report = phone
        .send_files(session.id.clone(), vec![Picked::image(png(400_000))])
        .unwrap();
    assert_eq!((report.count, report.arrived), (1, 1), "{report:?}");
    assert_eq!(phone.sending(), None, "done");
    let images = env.host_dir().join("images").join(&session.id);
    let saved = files_in(&images);
    assert_eq!(saved.len(), 1, "{saved:?}");
    phone.send_key(hq_mobile::Key::Enter).unwrap();
    wait_until("the pasted path", || screen_has("second:/"));
    let line = screen_text(&phone.screen().unwrap()).replace('\n', "");
    let name = saved[0].file_name().unwrap().to_string_lossy().into_owned();
    assert!(line.contains(&name), "{line}");

    // Away and back: home and the open terminal come back by themselves.
    phone.disconnect();
    assert_eq!(phone.status(), LinkStatus::Off);
    // Leaving closes the connection, so the computer hears it at once rather than after
    // QUIC's idle timeout.
    wait_until("the computer heard the phone leave", || {
        env.log().contains("reason=closed by peer: bye")
    });
    phone.connect();
    wait_until("reconnected", || phone.status() == LinkStatus::Connected);
    wait_until("the terminal reattached", || {
        screen_has("got:from-the-core")
    });

    // The computer as the phone saw it is saved for next time.
    let saved = std::fs::read_to_string(folder.join("computers.json")).unwrap();
    assert!(saved.contains(&computer.id), "{saved}");
    assert!(
        !saved.contains("from-the-core"),
        "no content is kept: {saved}"
    );

    // Taken out of the sidebar on the computer, added back from the phone.
    let mut local = env.connect();
    assert!(matches!(
        local.request(&Request::Remove {
            sessions: vec![session.id.clone()]
        }),
        Response::Done
    ));
    wait_until("offered to add", || {
        phone
            .past_conversations()
            .iter()
            .any(|past| past.id == session.id)
    });
    phone.add(session.id.clone()).unwrap();
    wait_until("back in the sidebar", || {
        home_ids(&phone.home()).contains(&session.id)
    });

    // Stopped on the computer, resumed from the phone.
    phone.close_terminal();
    assert!(matches!(
        local.request(&Request::Kill {
            session: session.id.clone()
        }),
        Response::Done
    ));
    wait_until("inactive on the phone", || {
        phone
            .home()
            .ungrouped
            .iter()
            .any(|row| row.id == session.id && row.status == RowStatus::Inactive)
    });
    phone.resume(session.id.clone()).unwrap();
    phone.open_session(session.id.clone(), 54, 40).unwrap();
    wait_until("the resumed agent's output", || screen_has("stub-ready"));
    local.close();

    // Unpair removes the phone on the computer too.
    assert!(phone.unpair(computer.id).unwrap());
    assert_eq!(phone.status(), LinkStatus::NoComputer);
    assert!(phone.computers().is_empty());
    let mut local = env.connect();
    wait_until("the phone removed on the computer", || {
        matches!(
            local.request(&Request::RemoteDevices {}),
            Response::RemoteDevices { devices } if devices.is_empty()
        )
    });
    // The host closing the connection afterwards does not bring "reconnecting" back.
    wait_until("the computer closed the connection", || {
        env.log().contains("remote unpaired")
    });
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(phone.status(), LinkStatus::NoComputer);
    local.close();
    shower.close();
}

#[test]
fn a_phone_removed_on_the_computer_hears_so() {
    use hq_mobile::{LinkStatus, Phone, new_phone_key};

    let mut env = TestEnv::new("removed");
    env.start_daemon();
    let (mut shower, code) = env.remote_on_and_pair();
    let folder = env.root.join("phone");
    std::fs::create_dir_all(&folder).unwrap();
    let phone = Phone::new(new_phone_key(), folder.to_string_lossy().into_owned()).unwrap();
    phone.pair(code, "Removed Phone".into()).unwrap();
    shower.next_response();
    wait_until("connected", || phone.status() == LinkStatus::Connected);
    let mut local = env.connect();
    assert!(matches!(
        local.request(&Request::RemoteRemove {
            device: "removed phone".into()
        }),
        Response::Done
    ));
    // Removed while connected: it is told, although remote control stops with it, the
    // last phone (remote-follows-paired-phones D5).
    wait_until("told it is not known", || {
        phone.status() == LinkStatus::NotKnown
    });
    // A used code does not pair again.
    let used = phone.pair(code_again(&mut shower), "Removed Phone".into());
    assert!(used.is_err());
    local.close();
}

#[test]
fn a_known_phone_pairs_again_with_a_new_code() {
    use hq_mobile::{LinkStatus, Phone, new_phone_key};

    let mut env = TestEnv::new("repair");
    env.start_daemon();
    let (mut shower, code) = env.remote_on_and_pair();
    let folder = env.root.join("phone");
    std::fs::create_dir_all(&folder).unwrap();
    let phone = Phone::new(new_phone_key(), folder.to_string_lossy().into_owned()).unwrap();
    phone.pair(code, "Phone".into()).unwrap();
    shower.next_response();
    wait_until("connected", || phone.status() == LinkStatus::Connected);

    // The computer still knows the phone: a new code pairs it again all the same.
    let again = match shower.request(&Request::RemotePair {}) {
        Response::RemotePairing { code, .. } => on_loopback(&code),
        other => panic!("no code: {other:?}"),
    };
    phone.pair(again, "Phone Again".into()).unwrap();
    assert_eq!(phone.computers().len(), 1);
    let mut local = env.connect();
    match local.request(&Request::RemoteDevices {}) {
        Response::RemoteDevices { devices } => {
            assert_eq!(devices.len(), 1, "{devices:?}");
            assert_eq!(devices[0].name, "Phone Again");
        }
        other => panic!("unexpected answer {other:?}"),
    }
    local.close();
}

/// The code `shower` showed, used once already.
fn code_again(shower: &mut Conn) -> String {
    match shower.request(&Request::RemotePair {}) {
        Response::RemotePairing { code, .. } => {
            // Spoil the secret: the code's form stays, the secret no longer matches.
            let mut parts: Vec<&str> = code.split('|').collect();
            let spoiled = "a".repeat(26);
            *parts.last_mut().unwrap() = &spoiled;
            parts.join("|")
        }
        other => panic!("no code: {other:?}"),
    }
}

#[test]
fn pairing_codes_work_once_and_briefly() {
    let mut env = TestEnv::new("pairing");
    env.start_daemon();

    // An unknown phone without a code learns nothing.
    let (mut shower, code) = env.remote_on_and_pair();
    let mut stranger = Phone::new();
    stranger.connect(&code);
    stranger.request(&Request::Hello {
        protocol: PROTOCOL_VERSION,
    });
    match stranger.next_response() {
        Some(Response::Error { code, .. }) => assert_eq!(code, ErrorCode::NotAllowed),
        other => panic!("a stranger got {other:?}"),
    }
    assert_eq!(stranger.next(), None);

    // Used once: a second phone with the same code is refused.
    assert!(matches!(
        Phone::new().pair(&code, "First"),
        Some(Response::Paired { .. })
    ));
    assert!(matches!(
        shower.next_response(),
        Response::RemotePairUsed { .. }
    ));
    assert!(matches!(
        Phone::new().pair(&code, "Second"),
        Some(Response::Error { .. })
    ));

    // Five wrong codes void the one shown.
    let code = match shower.request(&Request::RemotePair {}) {
        Response::RemotePairing { code, .. } => code,
        other => panic!("no code: {other:?}"),
    };
    let wrong = format!("{}{}", &code[..code.len() - 26], "a".repeat(26));
    for _ in 0..5 {
        assert!(matches!(
            Phone::new().pair(&wrong, "Guess"),
            Some(Response::Error { .. })
        ));
    }
    assert!(matches!(
        shower.next_response(),
        Response::RemotePairExpired { reason } if reason.contains("wrong")
    ));
    assert!(matches!(
        Phone::new().pair(&code, "Right but late"),
        Some(Response::Error { .. })
    ));

    // Withdrawn when the client showing it leaves.
    let mut leaving = env.connect();
    let code = match leaving.request(&Request::RemotePair {}) {
        Response::RemotePairing { code, .. } => code,
        other => panic!("no code: {other:?}"),
    };
    leaving.close();
    wait_until("the code withdrawn", || {
        env.log().contains("remote pairing code withdrawn")
    });
    assert!(matches!(
        Phone::new().pair(&code, "After close"),
        Some(Response::Error { .. })
    ));

    let mut local = env.connect();
    match local.request(&Request::RemoteDevices {}) {
        Response::RemoteDevices { devices } => {
            let names: Vec<String> = devices.into_iter().map(|device| device.name).collect();
            assert_eq!(names, ["First"]);
        }
        other => panic!("unexpected devices answer {other:?}"),
    }

    // Keep the paired device on disk so the gateway remains reachable after expiry.
    // Only this phase needs a short lifetime. The guesses above open five connections.
    assert!(matches!(local.request(&Request::Stop {}), Response::Done));
    assert!(env.daemons.pop().unwrap().wait().unwrap().success());
    env.spawn_daemon(env.command().env("HQ_REMOTE_PAIR_SECS", "2"));
    let (mut shower, code) = env.remote_on_and_pair();
    assert!(matches!(
        shower.next_response(),
        Response::RemotePairExpired { .. }
    ));
    assert!(matches!(
        Phone::new().pair(&code, "Late"),
        Some(Response::Error { .. })
    ));
}

/// Remote control runs while a phone is paired; removing the last one stops it and closes
/// the phone (remote-follows-paired-phones D1).
#[test]
fn removing_the_last_phone_stops_remote_control() {
    let mut env = TestEnv::new("remoteoff");
    env.start_daemon();
    let running = |env: &TestEnv| match env.connect().request(&Request::RemoteStatus {}) {
        Response::RemoteStatus { running, .. } => running,
        other => panic!("unexpected status {other:?}"),
    };
    assert!(!running(&env), "no phone, no endpoint");
    let (_shower, code) = env.remote_on_and_pair();
    let mut phone = Phone::new();
    assert!(matches!(
        phone.pair(&code, "Phone"),
        Some(Response::Paired { .. })
    ));
    assert!(running(&env));
    assert!(matches!(
        env.connect().request(&Request::RemoteRemove {
            device: "phone".into()
        }),
        Response::Done
    ));
    while phone.next().is_some() {}
    assert!(!running(&env), "{}", env.log());
    assert!(env.log().contains("remote disabled"));
    // Older clients' switch only answers the status now.
    assert!(matches!(
        env.connect().request(&Request::RemoteSet { enabled: true }),
        Response::RemoteStatus { running: false, .. }
    ));
}

/// A code shown with no phone paired starts remote control for its lifetime only.
#[test]
fn an_unused_code_stops_remote_control_again() {
    let mut env = TestEnv::new("remotecode");
    env.spawn_daemon(env.command().env("HQ_REMOTE_PAIR_SECS", "1"));
    let (mut shower, _code) = env.remote_on_and_pair();
    assert!(env.log().contains("remote enabled"));
    assert!(matches!(
        shower.next_response(),
        Response::RemotePairExpired { .. }
    ));
    wait_until("the endpoint to stop", || {
        env.log().contains("remote disabled")
    });
}

#[test]
fn stopping_the_host_closes_phones_at_once() {
    let mut env = TestEnv::new("remotestop");
    env.start_daemon();
    let (_shower, code) = env.remote_on_and_pair();
    let mut phone = Phone::new();
    assert!(matches!(
        phone.pair(&code, "Phone"),
        Some(Response::Paired { .. })
    ));
    assert!(matches!(
        env.connect().request(&Request::Stop {}),
        Response::Done
    ));
    // `next` gives up after WAIT, well before QUIC's idle timeout would end it.
    while phone.next().is_some() {}
}

#[test]
fn the_terminal_is_sized_for_the_device_in_use() {
    let mut env = TestEnv::new("inuse");
    env.stub("agy", SIZE_STUB);
    env.start_daemon();
    let session = env.create(Agent::Agy);
    let attach = |conn: &mut Conn, cols, rows| {
        assert!(matches!(
            conn.request(&Request::Attach {
                session: session.id.clone(),
                cols,
                rows
            }),
            Response::Attached { .. }
        ));
    };
    let mut desktop = env.connect();
    attach(&mut desktop, 160, 45);
    desktop.output_until("stub-ready");
    desktop.in_use_until(&Holder::Here);
    let mut phone = env.connect();
    attach(&mut phone, 54, 40);
    desktop.output_until("size:40 54");
    // Each client is told who has the terminal, from its own side
    // (fix-terminal-in-use-elsewhere D1).
    phone.in_use_until(&Holder::Here);
    desktop.in_use_until(&Holder::Computer);

    // Back on the desktop.
    desktop.send(&Request::Focus {});
    desktop.output_until("size:45 160");
    desktop.in_use_until(&Holder::Here);
    phone.in_use_until(&Holder::Computer);
    // The phone types: its size.
    phone.send_frame(&Frame::Input(b"x".to_vec()));
    desktop.output_until("size:40 54");
    phone.in_use_until(&Holder::Here);
    desktop.in_use_until(&Holder::Computer);
    // A desktop resize while the phone is in use waits; a terminal reply does not count
    // as using the desktop.
    desktop.send(&Request::Resize {
        cols: 150,
        rows: 45,
    });
    desktop.send_frame(&Frame::Input(b"\x1b[?6c".to_vec()));
    desktop.send(&Request::Focus {});
    let seen = desktop.output_until("size:45 150");
    assert!(!seen.contains("size:45 160"), "{seen}");
    // The phone leaves while not in use: nothing changes; then the desktop is alone.
    phone.send_frame(&Frame::Input(b"y".to_vec()));
    desktop.output_until("size:40 54");
    assert!(matches!(
        phone.request(&Request::Detach {}),
        Response::Detached
    ));
    desktop.output_until("size:45 150");
    desktop.in_use_until(&Holder::Here);
}

#[test]
fn hq_remote_pairs_lists_and_removes() {
    let mut env = TestEnv::new("remotecli");
    env.settings("# kept\n[font]\nsize = 15\n");
    env.start_daemon();
    let off = env.hq(&["remote", "status"]);
    assert!(
        String::from_utf8_lossy(&off.stdout).contains("no device is paired"),
        "{off:?}"
    );
    let gone = env.hq(&["remote", "on"]);
    assert!(!gone.status.success(), "no switch any more");

    // `pair` waits for the phone and names it.
    let mut pair = env
        .command()
        .args(["remote", "pair"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut out = BufReader::new(pair.stdout.take().unwrap());
    let code = loop {
        let mut line = String::new();
        assert!(
            std::io::BufRead::read_line(&mut out, &mut line).unwrap() > 0,
            "no code printed"
        );
        if line.starts_with("hqp2|") {
            break line.trim().to_owned();
        }
    };
    assert!(matches!(
        Phone::new().pair(&code, "Pixel Test"),
        Some(Response::Paired { .. })
    ));
    let mut rest = String::new();
    std::io::Read::read_to_string(&mut out, &mut rest).unwrap();
    assert!(pair.wait().unwrap().success());
    assert!(rest.contains("Paired Pixel Test."), "{rest}");
    assert!(
        rest.contains("Get the phone app: https://github.com/alfonsusenrico/headquarter/releases/latest/download/headquarter-android.apk"),
        "{rest}"
    );
    assert!(!rest.contains('\x1b'), "no colours when piped: {rest}");
    let on = env.hq(&["remote", "status"]);
    assert!(String::from_utf8_lossy(&on.stdout).contains("Remote control is on."));

    let devices = env.hq(&["remote", "devices"]);
    assert!(String::from_utf8_lossy(&devices.stdout).contains("Pixel Test"));
    let removed = env.hq(&["remote", "remove", "pixel test"]);
    assert!(removed.status.success(), "{removed:?}");
    let devices = env.hq(&["remote", "devices"]);
    assert!(String::from_utf8_lossy(&devices.stdout).contains("No paired devices"));
    let off = env.hq(&["remote", "status"]);
    assert!(String::from_utf8_lossy(&off.stdout).contains("Remote control is off"));
    let settings =
        std::fs::read_to_string(env.root.join("config/headquarter/config.toml")).unwrap();
    assert_eq!(
        settings, "# kept\n[font]\nsize = 15\n",
        "the settings file is left alone"
    );
}

/// A host started with a phone paired runs the gateway; an older file's switch alone does
/// not (remote-follows-paired-phones D1, D2).
#[test]
fn a_host_with_a_paired_phone_starts_the_gateway() {
    let mut env = TestEnv::new("remotestart");
    env.settings("[remote]\nenabled = true\n");
    env.start_daemon();
    assert!(matches!(
        env.connect().request(&Request::RemoteStatus {}),
        Response::RemoteStatus { running: false, .. }
    ));
    let (_shower, code) = env.remote_on_and_pair();
    assert!(matches!(
        Phone::new().pair(&code, "Phone"),
        Some(Response::Paired { .. })
    ));
    assert!(matches!(
        env.connect().request(&Request::Stop {}),
        Response::Done
    ));
    let socket = env.host_dir().join("agentd.sock");
    wait_until("the host to stop", || UnixStream::connect(&socket).is_err());
    env.start_daemon();
    wait_until("the gateway", || {
        matches!(
            env.connect().request(&Request::RemoteStatus {}),
            Response::RemoteStatus {
                enabled: true,
                running: true,
                ..
            }
        )
    });
}

#[test]
fn remote_control_keeps_an_idle_host_up() {
    let mut env = TestEnv::new("remoteidle");
    let daemon = env
        .command()
        .env("HQ_IDLE_EXIT_SECS", "1")
        .arg("daemon")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    env.daemons.push(daemon);
    let socket = env.host_dir().join("agentd.sock");
    wait_until("host socket", || UnixStream::connect(&socket).is_ok());
    let (shower, code) = env.remote_on_and_pair();
    assert!(matches!(
        Phone::new().pair(&code, "Phone"),
        Some(Response::Paired { .. })
    ));
    shower.close();
    wait_until("the gateway", || env.log().contains("remote enabled"));
    // Idle for well past the timeout with no client: a phone could not start it again.
    std::thread::sleep(Duration::from_secs(3));
    assert!(
        env.daemons[0].try_wait().unwrap().is_none(),
        "the host exited"
    );
    // With the last phone removed, the host idles out as before.
    let mut local = env.connect();
    assert!(matches!(
        local.request(&Request::RemoteRemove {
            device: "phone".into()
        }),
        Response::Done
    ));
    local.close();
    // Watch the process, not the socket: every connection counts as a client.
    let deadline = Instant::now() + WAIT;
    while env.daemons[0].try_wait().unwrap().is_none() {
        assert!(
            Instant::now() < deadline,
            "the idle host did not exit:\n{}",
            env.log()
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(env.log().contains("reason=idle"), "{}", env.log());
}

/// Starts a child that keeps a core busy until the agent ends, then idles.
const BUSY_STUB: &str = r#"if [ "$1" = "agents" ]; then echo '[]'; exit 0; fi
agent=$$
( while kill -0 "$agent" 2>/dev/null; do :; done ) &
printf 'busy-stub\n'
sleep 30
"#;

#[test]
fn resources_cover_what_a_session_started_and_only_running_sessions() {
    let mut env = TestEnv::new("resources");
    env.stub("claude", BUSY_STUB);
    env.start_daemon();
    let session = env.create(Agent::Claude);
    let footprint = |env: &TestEnv| match env.connect().request(&Request::Resources {}) {
        Response::Resources { host, sessions } => {
            assert!(host.memory > 0, "the host measures itself");
            assert_eq!(host.processes, 1);
            sessions
                .into_iter()
                .find(|entry| entry.session == session.id)
                .map(|entry| entry.footprint)
        }
        other => panic!("unexpected resources answer {other:?}"),
    };

    wait_until("the busy child", || {
        footprint(&env).is_some_and(|footprint| footprint.processes >= 2)
    });
    // On Linux a process reads 0% until an earlier sample found CPU time on it, so a child
    // first sampled as it started still reads 0% once more. Samples stay a second apart:
    // each figure is the average since the one before.
    let busy_now = |footprint: &Footprint| footprint.cpu.is_some_and(|cpu| cpu > 50.0);
    let mut busy = Footprint::default();
    for _ in 0..5 {
        std::thread::sleep(Duration::from_secs(1));
        busy = footprint(&env).expect("a running session has figures");
        if busy_now(&busy) {
            break;
        }
    }
    assert!(busy.processes >= 2, "the child counts: {busy:?}");
    assert!(busy.memory > 0);
    assert!(busy_now(&busy), "the busy child's CPU shows: {busy:?}");

    assert!(matches!(
        env.connect().request(&Request::Kill {
            session: session.id.clone()
        }),
        Response::Done
    ));
    wait_until("ended", || !env.session(&session.id).live);
    assert_eq!(footprint(&env), None, "a stopped session has no entry");
}

/// A stand-in agy at `version`: reports itself idle as it starts and answers `/usage`
/// with `usage`.
fn versioned_agy(version: &str, usage: &str) -> String {
    format!(
        r#"case "$1" in
  --version) echo "{version}" ;;
  usage|-p) echo '{usage}' ;;
  *) printf '\033]7501;state=idle:app=antigravity\007'; sleep 30 ;;
esac
"#
    )
}

const AGY_USAGE_ANSWER: &str = r#"{"conversation_id":"","status":"SUCCESS","num_turns":0,"command":{"name":"usage","data":{"groups":[{"name":"Gemini Models","buckets":[{"id":"gemini-5h","window":"5h","remaining_fraction":0.58,"reset_time":"2100-01-01T00:00:00Z"}]}]}}}"#;

fn start_checking_daemon(env: &mut TestEnv) {
    let mut daemon = env.command();
    daemon.env("HQ_AGENT_CHECK_SECS", "1");
    env.daemons.push(
        daemon
            .arg("daemon")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let socket = env.host_dir().join("agentd.sock");
    wait_until("host socket", || UnixStream::connect(&socket).is_ok());
}

/// add-agent-update-check: a new version is checked once without a prompt, a failed check
/// reaches the app with the agent's usage, and a restart neither checks it again nor
/// forgets the failure.
#[test]
fn a_new_agent_version_is_checked_once_and_a_failure_is_reported() {
    let mut env = TestEnv::new("agentcheck");
    env.stub("codex", "exit 1");
    env.stub("claude", "exit 1");
    env.stub("agy", &versioned_agy("1.0.0", AGY_USAGE_ANSWER));
    start_checking_daemon(&mut env);
    let mut watcher = env.connect();
    assert!(matches!(
        watcher.request(&Request::Subscribe { usage: true }),
        Response::Done
    ));
    let passed = "agent check agent=agy version=1.0.0 status=ok usage=ok";
    let deadline = Instant::now() + Duration::from_secs(20);
    while !env.log().contains(passed) {
        assert!(
            Instant::now() < deadline,
            "no check of 1.0.0: {}",
            env.log()
        );
        std::thread::sleep(Duration::from_millis(100));
    }

    env.stub("agy", &versioned_agy("2.0.0", "not json"));
    let failed = hq_protocol::AgentCheck {
        agent: Agent::Agy,
        version: "2.0.0".into(),
        status: hq_protocol::CheckResult::Ok,
        usage: hq_protocol::CheckResult::Failed,
    };
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        assert!(Instant::now() < deadline, "no failed check: {}", env.log());
        if let Response::UsageChanged { agents } = watcher.next_response()
            && agents
                .iter()
                .any(|usage| usage.check.as_ref() == Some(&failed))
        {
            break;
        }
    }
    assert_eq!(
        env.log().matches("agent check agent=agy version=").count(),
        2,
        "each version once: {}",
        env.log()
    );

    // A restart keeps the failure and does not check the same version again.
    drop(watcher);
    assert!(matches!(
        env.connect().request(&Request::Stop {}),
        Response::Done
    ));
    let mut host = env.daemons.pop().unwrap();
    assert!(host.wait().unwrap().success());
    start_checking_daemon(&mut env);
    let agy = match env.connect().request(&Request::Usage {}) {
        Response::Usage { agents } => agents
            .into_iter()
            .find(|usage| usage.agent == Agent::Agy)
            .expect("agy is listed"),
        other => panic!("unexpected answer {other:?}"),
    };
    assert_eq!(agy.check, Some(failed.clone()));
    std::thread::sleep(Duration::from_secs(4));
    assert_eq!(
        env.log().matches("agent check agent=agy version=").count(),
        2,
        "2.0.0 is not checked again after a restart: {}",
        env.log()
    );

    // On demand: checked now, printed, and a failure exits with 1.
    let output = env.hq(&["agents", "--check"]);
    let text = String::from_utf8_lossy(&output.stdout);
    assert_eq!(output.status.code(), Some(1), "{text}");
    assert!(
        text.contains("agy     2.0.0  status at start: ok           usage: FAILED"),
        "{text}"
    );
    assert!(
        !env.log().contains("not json"),
        "nothing the agent showed is logged"
    );
}

/// Codex is checked in its newest session folder that still exists, and agy's trouble with
/// the owner's account is not its version's fault (fix-engine-status-and-usage-reads).
#[test]
fn a_check_skips_deleted_folders_and_does_not_blame_a_version_for_the_account() {
    let mut env = TestEnv::new("checkfolders");
    env.stub("claude", "exit 1");
    env.stub(
        "codex",
        r#"case "$1" in
  --version) echo "codex-cli 9.9.9" ;;
  app-server) exit 1 ;;
  *) printf '\033]7501;state=idle:app=codex\007'; sleep 30 ;;
esac
"#,
    );
    env.stub(
        "agy",
        r#"case "$1" in
  --version) echo "1.0.0" ;;
  usage|-p) echo 'Error: PERMISSION_DENIED (code 403): Verify your account to continue.' >&2; exit 1 ;;
  *) printf '\033]7501;state=idle:app=antigravity\007'; sleep 30 ;;
esac
"#,
    );
    env.start_daemon();
    let kept = env.create(Agent::Codex);
    std::thread::sleep(Duration::from_millis(20));
    let deleted = env.root.join("deleted");
    std::fs::create_dir_all(&deleted).unwrap();
    let newest = match env.connect().request(&Request::New {
        agent: Agent::Codex,
        cwd: deleted.to_string_lossy().into_owned(),
        args: vec![],
        term: None,
        name: None,
        group: None,
    }) {
        Response::Created { session } => session,
        other => panic!("unexpected create answer {other:?}"),
    };
    assert!(newest.last_activity_at > kept.last_activity_at);
    std::fs::remove_dir_all(&deleted).unwrap();

    let output = env.hq(&["agents", "--check"]);
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(
        text.contains("codex   9.9.9  status at start: ok"),
        "{text}\n{}",
        env.log()
    );
    assert!(
        text.contains("agy     1.0.0  status at start: ok           usage: not checked"),
        "{text}"
    );

    assert!(matches!(
        env.connect().request(&Request::RefreshUsage {}),
        Response::Done
    ));
    let agy = match env.connect().request(&Request::Usage {}) {
        Response::Usage { agents } => agents
            .into_iter()
            .find(|usage| usage.agent == Agent::Agy)
            .expect("agy is listed"),
        other => panic!("unexpected answer {other:?}"),
    };
    assert_eq!(
        agy.problem.as_deref(),
        Some(
            "Google needs you to sign in or verify your account for agy. Open agy once and follow what it asks, then refresh."
        )
    );
    assert_eq!(agy.check, None, "no notice about the version");
    assert!(
        env.log()
            .contains("usage read agent=agy failed reason=agy: Error: PERMISSION_DENIED"),
        "{}",
        env.log()
    );
}

/// A PNG's first bytes, then filler: enough for the host's format check.
fn png(bytes: usize) -> Vec<u8> {
    let mut image = b"\x89PNG\r\n\x1a\n".to_vec();
    image.resize(bytes, 7);
    image
}

/// Sends `image` on a new connection, in frames of `chunk` bytes, and returns the host's
/// last answer.
fn upload(env: &TestEnv, session: &str, image: &[u8], chunk: usize) -> Response {
    let mut conn = env.connect();
    match conn.request(&Request::Upload {
        session: session.to_owned(),
        size: image.len() as u64,
    }) {
        Response::UploadReady {} => {}
        refused => return refused,
    }
    for part in image.chunks(chunk) {
        conn.send_frame(&Frame::Input(part.to_vec()));
    }
    conn.next_response()
}

fn files_in(folder: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(folder)
        .map(|entries| entries.flatten().map(|entry| entry.path()).collect())
        .unwrap_or_default()
}

#[test]
fn images_are_checked_saved_privately_and_go_with_their_session() {
    let mut env = TestEnv::new("images");
    env.stub("agy", INTERACTIVE_STUB);
    env.start_daemon();
    let session = env.create(Agent::Agy);
    let folder = env.host_dir().join("images").join(&session.id);

    // A screenshot in several frames: saved for the session, private, its path answered.
    let image = png(600_000);
    let Response::Uploaded { path } = upload(&env, &session.id, &image, 256 * 1024) else {
        panic!("not saved");
    };
    let path = PathBuf::from(path);
    assert_eq!(path.parent().unwrap(), folder);
    assert!(path.extension().is_some_and(|extension| extension == "png"));
    assert_eq!(std::fs::read(&path).unwrap(), image);
    assert_eq!(mode(&path), 0o600);
    assert_eq!(mode(&folder), 0o700);
    assert_eq!(mode(&env.host_dir().join("images")), 0o700);

    // Too large: refused before any byte.
    let mut conn = env.connect();
    let refused = conn.request(&Request::Upload {
        session: session.id.clone(),
        size: 10 * 1024 * 1024 + 1,
    });
    assert!(
        matches!(&refused, Response::Error { code: ErrorCode::TooLarge, message } if message == "The image is larger than 10 MB"),
        "{refused:?}"
    );

    // Not an image, whatever the client says.
    let refused = upload(&env, &session.id, b"%PDF-1.7\n%%EOF", 1024);
    assert!(
        matches!(&refused, Response::Error { message, .. } if message == "Only PNG, JPEG, GIF or WebP images can be sent"),
        "{refused:?}"
    );

    // An unknown session.
    let refused = upload(&env, "no-such-session", &png(100), 1024);
    assert!(
        matches!(&refused, Response::Error { code: ErrorCode::NotFound, message } if message == "The session is no longer there"),
        "{refused:?}"
    );

    // Cut short by the connection ending, and by another request: nothing kept.
    let mut conn = env.connect();
    conn.request(&Request::Upload {
        session: session.id.clone(),
        size: 1000,
    });
    conn.send_frame(&Frame::Input(png(500)));
    conn.close();
    let mut conn = env.connect();
    conn.request(&Request::Upload {
        session: session.id.clone(),
        size: 1000,
    });
    conn.send_frame(&Frame::Input(png(500)));
    let interrupted = conn.request(&Request::List {});
    assert!(
        matches!(&interrupted, Response::Error { message, .. } if message == "The image was cut short by another request"),
        "{interrupted:?}"
    );
    wait_until("partial files removed", || files_in(&folder).len() == 1);

    // The log names the session, size and kind, never the path.
    let log = env.log();
    assert!(
        log.contains(&format!(
            "image saved session={} bytes=600000 kind=png",
            session.id
        )),
        "{log}"
    );
    assert!(log.contains("reason=size") && log.contains("reason=kind"));
    assert!(log.contains("reason=cut short"));
    assert!(!log.contains(&path.to_string_lossy().into_owned()), "{log}");

    // Closing the session deletes its images.
    assert!(matches!(
        env.connect().request(&Request::Close {
            session: session.id.clone()
        }),
        Response::Done
    ));
    assert!(!folder.exists());
}

#[test]
fn the_host_deletes_images_past_a_week_when_it_starts() {
    let mut env = TestEnv::new("old-images");
    env.stub("agy", INTERACTIVE_STUB);
    env.start_daemon();
    let session = env.create(Agent::Agy);
    assert!(matches!(
        env.connect().request(&Request::Stop {}),
        Response::Done
    ));
    assert!(env.daemons.pop().unwrap().wait().unwrap().success());

    let images = env.host_dir().join("images");
    let day = 24 * 60 * 60 * 1000;
    let now = hq_signals::now_ms();
    let kept = images.join(&session.id);
    std::fs::create_dir_all(&kept).unwrap();
    let old = kept.join(format!("{}-0.png", now - 8 * day));
    let fresh = kept.join(format!("{}-1.png", now - day));
    let gone = images.join("a-session-no-longer-there");
    std::fs::create_dir_all(&gone).unwrap();
    for file in [&old, &fresh, &gone.join(format!("{now}-2.png"))] {
        std::fs::write(file, png(64)).unwrap();
    }

    env.start_daemon();
    // The socket listens a moment before the start's sweep is done.
    wait_until("the start's sweep", || {
        env.log().contains("images deleted count=2")
    });
    assert!(!old.exists(), "a week old");
    assert!(fresh.exists());
    assert!(!gone.exists(), "its session left the sidebar");
}

/// Claude Code also runs the status line with a session's older limits (resume, a mode
/// change, prompt-cache expiry): the helper keeps the newer week (fix-claude-usage-going-back).
#[test]
fn an_idle_sessions_older_limits_do_not_replace_newer_ones() {
    let env = TestEnv::new("olderlimits");
    let report = |used: u64, resets_at: u64| {
        let mut helper = env
            .command()
            .arg("hook-statusline")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let line = format!(
            r#"{{"session_id":"conv","rate_limits":{{"seven_day":{{"used_percentage":{used},"resets_at":{resets_at}}}}}}}"#
        );
        helper
            .stdin
            .take()
            .unwrap()
            .write_all(line.as_bytes())
            .unwrap();
        assert!(helper.wait().unwrap().success());
        let saved: serde_json::Value = serde_json::from_slice(
            &std::fs::read(env.host_dir().join("quota/claude.json")).unwrap(),
        )
        .unwrap();
        saved["windows"][0]["used_percent"].as_f64().unwrap()
    };
    let saturday = 1_800_000_000;
    assert_eq!(report(59, saturday), 59.0);
    assert_eq!(report(58, saturday), 59.0, "an idle session's older 58%");
    assert_eq!(report(60, saturday), 60.0);
    assert_eq!(report(2, saturday + 7 * 24 * 3600), 2.0, "a new week");
}

/// A Codex session in which nothing was sent has no conversation id; started again with the
/// host, it opens a new conversation, not Codex's picker of other conversations
/// (fix-codex-empty-resume D1).
#[test]
fn an_empty_codex_session_starts_fresh_with_the_host() {
    let mut env = TestEnv::new("codexfresh");
    env.stub("codex", RECORDING_STUB);
    env.start_daemon();
    let session = env.create(Agent::Codex);
    let args = env.root.join("stub-args.txt");
    wait_until("the first launch", || args.exists());
    assert!(matches!(
        env.connect().request(&Request::Stop {}),
        Response::Done
    ));
    assert!(env.daemons.pop().unwrap().wait().unwrap().success());
    std::fs::remove_file(&args).unwrap();

    env.start_daemon();
    wait_until("started again", || env.session(&session.id).live);
    wait_until("the second launch", || args.exists());
    let launched = std::fs::read_to_string(&args).unwrap();
    assert!(!launched.lines().any(|arg| arg == "resume"), "{launched:?}");
    assert!(
        env.log().contains(&format!(
            "session started id={} agent=codex resume=true known_conversation=false",
            session.id
        )),
        "{}",
        env.log()
    );
}

/// Two hosts on two computers, both linked through this app's one endpoint
/// (add-shared-host-endpoint D1, D2): both answer at once, and closing one link leaves the
/// other working.
#[test]
fn one_endpoint_links_two_hosts_at_once() {
    let mut mac = TestEnv::new("twomac");
    mac.stub("agy", INTERACTIVE_STUB);
    mac.start_daemon();
    let mut server = TestEnv::new("twosrv");
    server.stub("agy", INTERACTIVE_STUB);
    server.start_daemon();
    let shared =
        hq_remote::client::ClientEndpoint::new(hq_remote::client::ClientKey::generate()).unwrap();
    let pair = |env: &TestEnv| {
        let (_shower, code) = env.remote_on_and_pair();
        let code = hq_remote::PairingCode::parse(&code).unwrap();
        hq_client::Link::pair(&shared, &code, "Studio PC")
            .unwrap()
            .0
    };
    let to_mac = pair(&mac);
    let to_server = pair(&server);
    let mac_host = hq_client::Host::Remote(to_mac.clone());
    let server_host = hq_client::Host::Remote(to_server.clone());
    assert!(
        to_mac.connected(),
        "pairing the server kept the Mac connected"
    );

    let on_mac = hq_client::create_session(&mac_host, Agent::Agy, &mac.work(), None).unwrap();
    let on_server =
        hq_client::create_session(&server_host, Agent::Agy, &server.work(), None).unwrap();
    // Both feeds open together on the one endpoint.
    let (_mac_feed, mac_list) = hq_client::SessionFeed::open(&mac_host, false).unwrap();
    let (_server_feed, server_list) = hq_client::SessionFeed::open(&server_host, false).unwrap();
    let ids = |list: &hq_client::Catalog| -> Vec<String> {
        list.sessions
            .iter()
            .map(|session| session.id.clone())
            .collect()
    };
    assert!(ids(&mac_list).contains(&on_mac.id) && !ids(&mac_list).contains(&on_server.id));
    assert!(ids(&server_list).contains(&on_server.id) && !ids(&server_list).contains(&on_mac.id));

    // Closing the Mac's link leaves the server's working; the Mac's dials again on use.
    to_mac.close();
    assert!(to_server.connected());
    assert!(hq_client::usage(&server_host).is_ok());
    assert!(hq_client::usage(&mac_host).is_ok());
    assert!(to_mac.connected() && to_server.connected());
}

/// A subscribed client (phone scroll pacing or desktop) must never block on a slow Codex
/// usage read when sending `Request::Usage {}`.
#[test]
fn subscribed_usage_request_does_not_block_on_slow_codex_read() {
    let mut env = TestEnv::new("fastusage");
    env.stub("codex", "sleep 4\nexit 1\n");
    env.stub("claude", "exit 1");
    env.stub("agy", "exit 1");
    env.start_daemon();

    let mut conn = env.connect();
    assert!(matches!(
        conn.request(&Request::Subscribe { usage: true }),
        Response::Done
    ));
    let started = std::time::Instant::now();
    conn.send(&Request::Usage {});
    loop {
        match conn.next_response() {
            Response::Usage { .. } => break,
            Response::UsageChanged { .. } => continue,
            other => panic!("unexpected response to subscribed Usage: {other:?}"),
        }
    }
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "subscribed Usage blocked for {:?}",
        started.elapsed()
    );
}

/// Own relays skip measuring n0's relays, so no `remote relay url=` choice line appears in the
/// host log (fix-phone-scroll-latency D2).
#[test]
fn own_relays_skip_n0_measurement() {
    let mut env = TestEnv::new("ownrelay");
    env.settings(
        r#"[remote]
relays = ["https://relay.example.com/"]
"#,
    );
    env.start_daemon();
    let (_shower, _code) = env.remote_on_and_pair();
    let log = env.log();
    assert!(
        !log.contains("remote relay url="),
        "own relays must not measure n0's: {log}"
    );
}

/// The host tracks the last device the owner deliberately interacted with across local
/// desktop, paired remote desktops, and multiple paired phones, ignoring background polls
/// and terminal query replies (add-phone-notifications D1).
#[test]
fn last_device_tracks_intentional_interaction_across_devices() {
    let mut env = TestEnv::new("lastdev");
    env.stub("agy", INTERACTIVE_STUB);
    env.start_daemon();
    let session = env.create(Agent::Agy);

    // Local subscriber starts as the host's last device (`Local`).
    let mut local = env.connect();
    assert!(matches!(
        local.request(&Request::Subscribe { usage: false }),
        Response::Done
    ));
    local.last_device_until(true);

    // Pair Phone A, Phone B (even with the same display name!), and a remote Desktop.
    let (_s1, code_a) = env.remote_on_and_pair();
    let mut phone_a = Phone::new();
    phone_a.pair(&code_a, "Phone");
    phone_a.request(&Request::Hello {
        protocol: PROTOCOL_VERSION,
    });
    assert!(matches!(
        phone_a.next_response(),
        Some(Response::Welcome { .. })
    ));
    phone_a.request(&Request::Subscribe { usage: false });
    assert!(matches!(phone_a.next_response(), Some(Response::Done)));
    phone_a.last_device_until(false);

    let (_s2, code_b) = env.remote_on_and_pair();
    let mut phone_b = Phone::new();
    phone_b.pair(&code_b, "Phone");
    phone_b.request(&Request::Hello {
        protocol: PROTOCOL_VERSION,
    });
    assert!(matches!(
        phone_b.next_response(),
        Some(Response::Welcome { .. })
    ));
    phone_b.request(&Request::Subscribe { usage: false });
    assert!(matches!(phone_b.next_response(), Some(Response::Done)));
    phone_b.last_device_until(false);

    let (_s3, code_pc) = env.remote_on_and_pair();
    let mut remote_pc = Phone::desktop();
    remote_pc.pair(&code_pc, "Windows PC");
    remote_pc.request(&Request::Hello {
        protocol: PROTOCOL_VERSION,
    });
    assert!(matches!(
        remote_pc.next_response(),
        Some(Response::Welcome { .. })
    ));
    remote_pc.request(&Request::Subscribe { usage: false });
    assert!(matches!(remote_pc.next_response(), Some(Response::Done)));
    remote_pc.last_device_until(false);

    // Phone A sends Interact: Phone A becomes last device; local, Phone B, and remote PC
    // all hear `here = false` (two phones with the same name never collide).
    phone_a.request(&Request::Interact {});
    phone_a.last_device_until(true);
    local.last_device_until(false);
    phone_b.last_device_until(false);
    remote_pc.last_device_until(false);

    // Automatic background traffic from local desktop (List, Usage, Resources, Visible,
    // Focus, Resize, and terminal DA/CPR replies) MUST NOT steal last_device from Phone A.
    let mut local_attached = env.connect();
    assert!(matches!(
        local_attached.request(&Request::List {}),
        Response::Sessions { .. }
    ));
    assert!(matches!(
        local_attached.request(&Request::Usage {}),
        Response::Usage { .. }
    ));
    assert!(matches!(
        local_attached.request(&Request::Resources {}),
        Response::Resources { .. }
    ));
    assert!(matches!(
        local.answer(&Request::Visible { visible: true }),
        Response::Done
    ));
    local_attached.send(&Request::Focus {});
    local_attached.send(&Request::Resize { cols: 80, rows: 24 });
    // Attach from Phone A first so we can verify an automatic terminal query reply on
    // another local connection doesn't flip ownership either:
    let mut local_poll = env.connect();
    assert!(matches!(
        local_poll.request(&Request::List {}),
        Response::Sessions { .. }
    ));
    // Re-attach local to test terminal report filtering on Frame::Input:
    assert!(matches!(
        local_attached.request(&Request::Attach {
            session: session.id.clone(),
            cols: 80,
            rows: 24,
        }),
        Response::Attached { .. }
    ));
    // Local Attach flipped to Local; flip back to Phone A and send a DA report from local.
    phone_a.last_device_until(false);
    phone_a.request(&Request::Interact {});
    phone_a.last_device_until(true);
    local.last_device_until(false);
    // Terminal DA1 reply `\x1b[?62;c` must NOT flip last_device back to Local.
    write_frame(
        &mut local_attached.writer,
        &Frame::Input(b"\x1b[?62;c".to_vec()),
    )
    .unwrap();
    // Confirm Phone A is STILL last_device by checking a fresh local subscriber sees false.
    let mut probe = env.connect();
    assert!(matches!(
        probe.request(&Request::Subscribe { usage: false }),
        Response::Done
    ));
    probe.last_device_until(false);

    // Paired remote Windows PC clicks (`Interact`): Phone A immediately hears `false`.
    remote_pc.request(&Request::Interact {});
    remote_pc.last_device_until(true);
    phone_a.last_device_until(false);

    // Phone B interacts: Phone B hears `true`, remote PC hears `false`, Phone A stays `false`.
    phone_b.request(&Request::Interact {});
    phone_b.last_device_until(true);
    remote_pc.last_device_until(false);

    // Local desktop types real input (`"hi"`): Phone B immediately hears `false`.
    write_frame(&mut local_attached.writer, &Frame::Input(b"hi".to_vec())).unwrap();
    local.last_device_until(true);
    phone_b.last_device_until(false);
}

/// End-to-end phone notifications with a real `hq_mobile::Phone` paired to a real host:
/// `NeedsYou` fires immediately when backgrounded and last-used, `Clear` fires when work
/// resumes, `replied` fires after the 10 s quiet window, desktop `Interact` triggers
/// `StandDown`, and zero session titles reach logs (add-phone-notifications).
#[test]
fn phone_core_alerts_notify_clear_settle_and_stand_down() {
    use hq_mobile::{LinkStatus, Phone, PhoneAlert, new_phone_key};

    const ALERT_STUB: &str = r#"printf '\033]7501;state=working\007'
while [ ! -e "$STUB_ARGS.ask" ]; do sleep 0.05; done
printf '\033]7501;state=blocked:kind=permission\007'
while [ ! -e "$STUB_ARGS.work" ]; do sleep 0.05; done
printf '\033]7501;state=working\007'
while [ ! -e "$STUB_ARGS.done" ]; do sleep 0.05; done
printf '\033]7501;state=done\007'
sleep 60
"#;

    let mut env = TestEnv::new("phalert");
    env.stub("agy", ALERT_STUB);
    env.start_daemon();
    let session = match env.connect().request(&Request::New {
        agent: Agent::Agy,
        cwd: env.work().to_string_lossy().into_owned(),
        args: Vec::new(),
        term: None,
        name: Some("Secret Login Task".into()),
        group: None,
    }) {
        Response::Created { session } => session,
        other => panic!("unexpected create: {other:?}"),
    };
    env.wait_status(&session.id, Status::Working);

    let (mut shower, code) = env.remote_on_and_pair();
    let folder = env.root.join("phone");
    std::fs::create_dir_all(&folder).unwrap();
    let phone = Phone::new(new_phone_key(), folder.to_string_lossy().into_owned()).unwrap();
    let computer = phone.pair(code, "Alert Phone".into()).unwrap();
    assert!(matches!(
        shower.next_response(),
        Response::RemotePairUsed { .. }
    ));
    wait_until("connected", || phone.status() == LinkStatus::Connected);
    phone.set_notifications(true, true);
    // Owner sends a prompt from the phone, then leaves the app / locks the phone.
    phone.open_session(session.id.clone(), 54, 40).unwrap();
    phone.edit(0, "go".into()).unwrap();
    phone.send_key(hq_mobile::Key::Enter).unwrap();
    phone.close_terminal();
    wait_until("phone is last device", || phone.is_last_device());
    phone.set_backgrounded(true);
    let _ = phone.take_alerts();

    let wait_alert = |what: &str, pred: &dyn Fn(&PhoneAlert) -> bool| -> PhoneAlert {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            for alert in phone.take_alerts() {
                if pred(&alert) {
                    return alert;
                }
            }
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(100));
        }
    };

    // 1. NeedsYou fires immediately.
    std::fs::write(env.root.join("stub-args.txt.ask"), "").unwrap();
    let asked = wait_alert(
        "needs-you alert",
        &|alert| matches!(alert, PhoneAlert::Notify { session_id, .. } if session_id == &session.id),
    );
    assert_eq!(
        asked,
        PhoneAlert::Notify {
            computer_id: computer.id.clone(),
            computer_name: computer.name.clone(),
            session_id: session.id.clone(),
            title: "Secret Login Task".into(),
            body: "Antigravity needs your permission".into(),
        }
    );

    // 2. Resuming work dismisses the notification.
    std::fs::write(env.root.join("stub-args.txt.work"), "").unwrap();
    let cleared = wait_alert(
        "clear alert",
        &|alert| matches!(alert, PhoneAlert::Clear { session_id, .. } if session_id == &session.id),
    );
    assert_eq!(
        cleared,
        PhoneAlert::Clear {
            computer_id: computer.id.clone(),
            session_id: session.id.clone(),
        }
    );

    // 3. DoneUnread settles after 10 s quiet and posts "replied".
    std::fs::write(env.root.join("stub-args.txt.done"), "").unwrap();
    let replied = wait_alert(
        "settled replied alert",
        &|alert| matches!(alert, PhoneAlert::Notify { session_id, .. } if session_id == &session.id),
    );
    assert_eq!(
        replied,
        PhoneAlert::Notify {
            computer_id: computer.id.clone(),
            computer_name: computer.name.clone(),
            session_id: session.id.clone(),
            title: "Secret Login Task".into(),
            body: "Antigravity replied".into(),
        }
    );

    // 4. Desktop interacts -> phone immediately receives StandDown and drops last_device.
    let mut desktop = env.connect();
    desktop.send(&Request::Interact {});
    let stood_down = wait_alert("stand-down alert", &|alert| {
        matches!(alert, PhoneAlert::StandDown { .. })
    });
    assert_eq!(
        stood_down,
        PhoneAlert::StandDown {
            computer_id: computer.id.clone(),
        }
    );
    assert!(!phone.is_last_device());

    // 5. Privacy: zero session titles in host log or phone link log.
    let host_log = env.log();
    let phone_log = phone.take_link_log().join("\n");
    assert!(
        !host_log.contains("Secret Login Task"),
        "title leaked to host log"
    );
    assert!(
        !phone_log.contains("Secret Login Task"),
        "title leaked to phone link log"
    );
    phone.disconnect();
}

/// After Codex `/new`, completing a turn in the same hosted session rebinds its
/// `agent_session_id` to the newly created rollout, while never stealing a rollout already
/// owned by another live Codex session in the same folder.
#[test]
fn codex_new_rebinds_conversation_without_stealing_other_live_session() {
    const TURN_STUB: &str = r#"printf '\033]7501;state=idle\007'
while IFS= read -r line; do
  printf '\033]7501;state=working\007'
  sleep 0.1
  printf '\033]7501;state=idle\007'
done"#;

    let mut env = TestEnv::new("codexnew");
    env.stub("codex", TURN_STUB);
    env.start_daemon();

    let write_rollout = |id: &str, model: &str| {
        let path = env.root.join(format!(
            "home/.codex/sessions/2026/12/04/rollout-{id}.jsonl"
        ));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(
            &path,
            format!(
                "{{\"type\":\"session_meta\",\"payload\":{{\"id\":\"{id}\",\"cwd\":\"{}\",\"source\":\"cli\"}}}}\n{{\"type\":\"turn_context\",\"payload\":{{\"model\":\"{model}\"}}}}\n",
                env.work().display()
            ),
        )
        .unwrap();
    };

    let first = env.create(Agent::Codex);
    let mut conn = env.connect();
    assert!(matches!(
        conn.request(&Request::Attach {
            session: first.id.clone(),
            cols: 80,
            rows: 24,
        }),
        Response::Attached { .. }
    ));

    // Turn 1 binds `first` to `conv-old`.
    write_rollout("conv-old", "gpt-5.1-codex");
    write_frame(&mut conn.writer, &Frame::Input(b"turn 1\n".to_vec())).unwrap();
    wait_until("first session bound to conv-old", || {
        env.sessions()
            .into_iter()
            .find(|s| s.id == first.id)
            .and_then(|s| s.agent_session_id)
            .as_deref()
            == Some("conv-old")
    });

    // Simulate `/new`: a newer rollout appears with a fresh mtime (>1 s newer).
    std::thread::sleep(Duration::from_millis(1100));
    write_rollout("conv-new", "gpt-5.3-codex");
    write_frame(&mut conn.writer, &Frame::Input(b"turn 2\n".to_vec())).unwrap();
    wait_until("first session rebound to conv-new after /new", || {
        env.sessions()
            .into_iter()
            .find(|s| s.id == first.id)
            .and_then(|s| s.agent_session_id)
            .as_deref()
            == Some("conv-new")
    });

    // A second live Codex session in the same folder completing a turn must NOT steal
    // `conv-new` while `first` is still live and owns it.
    let second = env.create(Agent::Codex);
    let mut conn2 = env.connect();
    assert!(matches!(
        conn2.request(&Request::Attach {
            session: second.id.clone(),
            cols: 80,
            rows: 24,
        }),
        Response::Attached { .. }
    ));
    write_frame(&mut conn2.writer, &Frame::Input(b"hello\n".to_vec())).unwrap();
    std::thread::sleep(Duration::from_millis(400));
    let second_conv = env
        .sessions()
        .into_iter()
        .find(|s| s.id == second.id)
        .and_then(|s| s.agent_session_id);
    assert_ne!(
        second_conv.as_deref(),
        Some("conv-new"),
        "second live Codex session must not steal conv-new owned by first live session"
    );
}

#[test]
fn agy_status_line_delivers_details_subagents_conversation_and_quota() {
    let mut env = TestEnv::new("agystatus");
    env.stub("agy", INTERACTIVE_STUB);
    env.stub("claude", "exit 1");
    env.stub("codex", "exit 1");
    env.start_daemon();

    let session = env.create(Agent::Agy);
    let mut watcher = env.connect();
    assert!(matches!(
        watcher.request(&Request::Subscribe { usage: true }),
        Response::Done
    ));
    watcher.send(&Request::FollowDetails {
        session: Some(session.id.clone()),
    });

    let payload = r#"{
        "email": "secret@example.com",
        "conversation_title": "Private Prompt Title",
        "transcript_path": "/Users/me/.gemini/secret.jsonl",
        "conversation_id": "agy-conv-99",
        "plan_tier": "Google AI Ultra",
        "model": { "display_name": "Gemini 4 Neon (XHigh)" },
        "context_window": {
            "context_window_size": 1048576,
            "used_percentage": 22.0,
            "remaining_percentage": 78.0,
            "total_input_tokens": 5000,
            "total_output_tokens": 300
        },
        "cost": { "total_usd": 0.15 },
        "subagents": [
            { "name": "s1", "role": "Codebase Researcher", "status": "running" }
        ],
        "task_count": 2,
        "quota": {
            "gemini-5h": { "remaining_fraction": 0.75, "reset_time": "2100-01-01T00:00:00Z" },
            "3p-5h": { "remaining_fraction": 1.0, "reset_time": "1970-01-01T00:00:00Z" }
        }
    }"#;
    let mut helper = env
        .command()
        .args([
            "hook-statusline",
            "--agent",
            "agy",
            "--socket",
            &env.host_dir().join("hooks.sock").to_string_lossy(),
        ])
        .env("HQ_SESSION", &session.id)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    helper
        .stdin
        .take()
        .unwrap()
        .write_all(payload.as_bytes())
        .unwrap();
    let output = helper.wait_with_output().unwrap();
    assert!(output.status.success());
    assert!(
        output.stdout.is_empty(),
        "without an owner status line, helper must emit empty stdout"
    );

    wait_until(
        "agy session received conversation_id and background work",
        || {
            let row = env.session(&session.id);
            row.agent_session_id.as_deref() == Some("agy-conv-99")
                && row.background.agents == 1
                && row.background.commands == 2
                && row.background.agent_title.as_deref() == Some("Codebase Researcher")
        },
    );

    let mut details_seen = false;
    let mut usage_seen = false;
    let deadline = Instant::now() + Duration::from_secs(10);
    while (!details_seen || !usage_seen) && Instant::now() < deadline {
        match watcher.next_response() {
            Response::DetailsChanged {
                session: id,
                details,
            } if id == session.id && details.model.as_deref() == Some("Gemini 4 Neon (XHigh)") => {
                assert_eq!(details.context_used_percent, Some(22.0));
                assert_eq!(details.context_left_percent, Some(78.0));
                assert_eq!(details.cost_usd, Some(0.15));
                details_seen = true;
            }
            Response::UsageChanged { agents } => {
                if let Some(agy) = agents.iter().find(|u| u.agent == Agent::Agy)
                    && agy.windows.len() == 2
                {
                    assert_eq!(
                        agy.account,
                        Some(hq_protocol::Account::Subscription {
                            plan: Some("Google AI Ultra".into())
                        })
                    );
                    usage_seen = true;
                }
            }
            _ => {}
        }
    }
    assert!(details_seen, "expected DetailsChanged for agy");
    assert!(usage_seen, "expected UsageChanged for agy");

    let log = env.log();
    assert!(!log.contains("secret@example.com"));
    assert!(!log.contains("Private Prompt Title"));
    assert!(!log.contains("secret.jsonl"));
}
