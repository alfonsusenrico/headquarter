//! End-to-end tests for host-side terminal VT snapshot catch-up (`fix-inline-catchup-replay`).

use std::io::BufReader;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use hq_protocol::{Frame, PROTOCOL_VERSION, Request, Response, read_frame, write_frame};
use hq_signals::event::Agent;

const HQ: &str = env!("CARGO_BIN_EXE_hq");

struct MiniEnv {
    root: PathBuf,
    daemon: Option<Child>,
}

impl MiniEnv {
    fn new(name: &str) -> Self {
        let root = PathBuf::from(format!("/tmp/hqcatch-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for dir in ["data", "home", "stubs", "work"] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
        }
        MiniEnv { root, daemon: None }
    }

    fn host_dir(&self) -> PathBuf {
        self.root.join("data").join("headquarter")
    }

    fn work(&self) -> PathBuf {
        self.root.join("work").canonicalize().unwrap()
    }

    fn stub(&self, name: &str, body: &str) {
        let path = self.root.join("stubs").join(name);
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn start_daemon(&mut self) {
        let child = Command::new(HQ)
            .arg("daemon")
            .env("XDG_DATA_HOME", self.root.join("data"))
            .env("HOME", self.root.join("home"))
            .env(
                "PATH",
                format!("{}:/usr/bin:/bin", self.root.join("stubs").display()),
            )
            .env("XDG_CONFIG_HOME", self.root.join("config"))
            .env("SHELL", "/nonexistent/shell")
            .env("HQ_SYSTEM_BIN_DIRS", "")
            .env("HQ_REMOTE_RELAYS", "none")
            .env("HQ_IDLE_EXIT_SECS", "30")
            .env_remove("HQ_SESSION")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        self.daemon = Some(child);
        let socket = self.host_dir().join("agentd.sock");
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            if UnixStream::connect(&socket).is_ok() {
                return;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        panic!("timed out waiting for host socket");
    }

    fn connect(&self) -> (BufReader<UnixStream>, UnixStream) {
        let stream = UnixStream::connect(self.host_dir().join("agentd.sock")).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let writer = stream.try_clone().unwrap();
        let mut reader = BufReader::new(stream);
        let mut writer = writer;
        write_frame(
            &mut writer,
            &Frame::request(&Request::Hello {
                protocol: PROTOCOL_VERSION,
            }),
        )
        .unwrap();
        match read_frame(&mut reader).unwrap() {
            Some(Frame::Control(bytes)) => match Response::parse(&bytes).unwrap() {
                Response::Welcome { .. } => (reader, writer),
                other => panic!("unexpected greeting: {other:?}"),
            },
            other => panic!("unexpected frame: {other:?}"),
        }
    }
}

impl Drop for MiniEnv {
    fn drop(&mut self) {
        if let Some(mut child) = self.daemon.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// An inline agent emitting >1.1 MiB of superseded RGB spinner frames and historical DSR
/// queries replays cleanly to a late attacher as a compact (<8 KiB) VT snapshot without
/// mid-CSI corruption or historical DSR queries.
#[test]
fn inline_spinner_burst_replays_as_compact_clean_snapshot() {
    let mut env = MiniEnv::new("spinner");
    env.stub(
        "agy",
        r#"printf '\033[?2004hSession started\r\n'
i=0
while [ "$i" -lt 3000 ]; do
  printf '\r\033[2K\033[38;2;138;180;255mThinking %04d ..................................\033[6n\033[0m' "$i"
  i=$((i + 1))
done
printf '\r\033[2K\033[38;2;74;222;128mFinal reply clean\033[0m\r\nready> '
sleep 30"#,
    );
    env.start_daemon();

    let (mut r1, mut w1) = env.connect();
    write_frame(
        &mut w1,
        &Frame::request(&Request::New {
            agent: Agent::Agy,
            cwd: env.work().display().to_string(),
            args: Vec::new(),
            term: Some("xterm-256color".into()),
            name: Some("spinner-check".into()),
            group: None,
        }),
    )
    .unwrap();
    let session_id = match read_frame(&mut r1).unwrap() {
        Some(Frame::Control(bytes)) => match Response::parse(&bytes).unwrap() {
            Response::Created { session } => session.id,
            other => panic!("unexpected response: {other:?}"),
        },
        other => panic!("unexpected frame: {other:?}"),
    };

    // Wait until the stub finishes its spinner burst and prints "ready> ".
    write_frame(
        &mut w1,
        &Frame::request(&Request::Attach {
            session: session_id.clone(),
            cols: 80,
            rows: 24,
        }),
    )
    .unwrap();
    let mut seen = String::new();
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline && !seen.contains("ready> ") {
        if let Ok(Some(Frame::Output(bytes))) = read_frame(&mut r1) {
            seen.push_str(&String::from_utf8_lossy(&bytes));
        }
    }
    assert!(seen.contains("ready> "), "stub finished burst");

    // Now attach a late viewer (simulating mobile/desktop reconnecting over a relay).
    let (mut r2, mut w2) = env.connect();
    write_frame(
        &mut w2,
        &Frame::request(&Request::Attach {
            session: session_id,
            cols: 48,
            rows: 24,
        }),
    )
    .unwrap();
    r2.get_ref()
        .set_read_timeout(Some(Duration::from_millis(600)))
        .unwrap();
    let mut replay = Vec::new();
    let collect_until = Instant::now() + Duration::from_millis(800);
    while Instant::now() < collect_until {
        match read_frame(&mut r2) {
            Ok(Some(Frame::Output(bytes))) => replay.extend_from_slice(&bytes),
            Ok(Some(_)) => {}
            _ => break,
        }
    }
    let replay_text = String::from_utf8_lossy(&replay);
    assert!(
        replay.len() < 8192,
        "catch-up snapshot should stay compact, got {} bytes",
        replay.len()
    );
    assert!(
        replay_text.contains("Session started"),
        "header preserved: {replay_text:?}"
    );
    assert!(
        replay_text.contains("Final reply clean"),
        "final reply preserved: {replay_text:?}"
    );
    assert!(
        replay_text.contains("ready>"),
        "prompt preserved: {replay_text:?}"
    );
    assert!(
        !replay_text.contains("\x1b[6n"),
        "historical DSR queries must never replay"
    );
    assert!(
        !replay_text.contains("Thinking 0000"),
        "superseded spinner frames must be gone"
    );
}

/// OSC 8 `file://` hyperlinks printed by an agent survive catch-up snapshot replay when a
/// viewer switches sessions and reattaches.
#[test]
fn osc8_file_hyperlinks_survive_session_reattach() {
    let mut env = MiniEnv::new("osc8");
    env.stub(
        "agy",
        r#"printf 'Previews: \033]8;;file:///tmp/demo%%20deck.pdf#L12\033\\Product\033]8;;\033\\ done\r\nready>\r\n'
sleep 30"#,
    );
    env.start_daemon();

    let (mut r1, mut w1) = env.connect();
    write_frame(
        &mut w1,
        &Frame::request(&Request::New {
            agent: Agent::Agy,
            cwd: env.work().display().to_string(),
            args: Vec::new(),
            term: Some("xterm-256color".into()),
            name: Some("osc8-check".into()),
            group: None,
        }),
    )
    .unwrap();
    let session_id = match read_frame(&mut r1).unwrap() {
        Some(Frame::Control(bytes)) => match Response::parse(&bytes).unwrap() {
            Response::Created { session } => session.id,
            other => panic!("unexpected response: {other:?}"),
        },
        other => panic!("unexpected frame: {other:?}"),
    };

    write_frame(
        &mut w1,
        &Frame::request(&Request::Attach {
            session: session_id.clone(),
            cols: 80,
            rows: 24,
        }),
    )
    .unwrap();
    let mut seen = String::new();
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline && !seen.contains("ready>") {
        if let Ok(Some(Frame::Output(bytes))) = read_frame(&mut r1) {
            seen.push_str(&String::from_utf8_lossy(&bytes));
        }
    }
    assert!(seen.contains("ready>"), "stub emitted link and prompt");
    drop((r1, w1));

    let (mut r2, mut w2) = env.connect();
    write_frame(
        &mut w2,
        &Frame::request(&Request::Attach {
            session: session_id,
            cols: 80,
            rows: 24,
        }),
    )
    .unwrap();
    r2.get_ref()
        .set_read_timeout(Some(Duration::from_millis(600)))
        .unwrap();
    let mut replay = Vec::new();
    let collect_until = Instant::now() + Duration::from_millis(800);
    while Instant::now() < collect_until {
        match read_frame(&mut r2) {
            Ok(Some(Frame::Output(bytes))) => replay.extend_from_slice(&bytes),
            Ok(Some(_)) => {}
            _ => break,
        }
    }
    let replay_text = String::from_utf8_lossy(&replay);
    assert!(
        replay_text.contains("\x1b]8;;file:///tmp/demo%20deck.pdf#L12\x07Product\x1b]8;;\x07"),
        "catch-up snapshot must replay OSC 8 hyperlink cleanly: {replay_text:?}"
    );
}

/// Prints like agy: 500 lines of chat, and all of them again after every size change. It
/// erases the screen and the scrollback first, asks for the keyboard mode, then lays the
/// chat out for a while. Notes each size in `sizes`.
const REPRINT_STUB: &str = r#"chat() { awk -v total=500 'BEGIN {
  for (i = 1; i <= total; i++) printf "chat line %d and some more words to fill it\033[K\r\n", i
  printf "ready> "
}'; }
trap 'stty size >> sizes; printf "\r\033[m\033[2J\033[3J\033[H\033[=5;1u\033[?u"; sleep 0.25; chat' WINCH
chat
while :; do sleep 0.1; done"#;

/// A viewer that only counts what it is sent.
struct Watcher {
    reader: BufReader<UnixStream>,
    writer: UnixStream,
}

impl Watcher {
    fn attach(env: &MiniEnv, session: &str, cols: u16, rows: u16) -> Watcher {
        let (reader, writer) = env.connect();
        let mut watcher = Watcher { reader, writer };
        watcher.send(&Request::Attach {
            session: session.to_owned(),
            cols,
            rows,
        });
        watcher
    }

    fn send(&mut self, request: &Request) {
        write_frame(&mut self.writer, &Frame::request(request)).unwrap();
    }

    /// Everything sent until nothing has come for `quiet`.
    fn output(&mut self, quiet: Duration) -> String {
        self.reader.get_ref().set_read_timeout(Some(quiet)).unwrap();
        let mut seen = Vec::new();
        while let Ok(Some(frame)) = read_frame(&mut self.reader) {
            if let Frame::Output(bytes) = frame {
                seen.extend_from_slice(&bytes);
            }
        }
        String::from_utf8_lossy(&seen).into_owned()
    }

    /// Waits for the agent's own `text`, then until nothing has come for `quiet`. It answers
    /// a resize only once it is up, however long its start takes.
    fn wait_for_start(&mut self, text: &str, quiet: Duration) {
        let deadline = Instant::now() + Duration::from_secs(20);
        let mut seen = String::new();
        while !seen.contains(text) {
            assert!(Instant::now() < deadline, "no {text:?} in {seen:?}");
            seen.push_str(&self.output(quiet));
        }
    }
}

fn start_agy(env: &mut MiniEnv, stub: &str) -> String {
    env.stub("agy", stub);
    env.start_daemon();
    let (mut reader, mut writer) = env.connect();
    write_frame(
        &mut writer,
        &Frame::request(&Request::New {
            agent: Agent::Agy,
            cwd: env.work().display().to_string(),
            args: Vec::new(),
            term: Some("xterm-256color".into()),
            name: None,
            group: None,
        }),
    )
    .unwrap();
    match read_frame(&mut reader).unwrap() {
        Some(Frame::Control(bytes)) => match Response::parse(&bytes).unwrap() {
            Response::Created { session } => session.id,
            other => panic!("unexpected response: {other:?}"),
        },
        other => panic!("unexpected frame: {other:?}"),
    }
}

const QUIET: Duration = Duration::from_millis(1300);

fn sizes(env: &MiniEnv) -> Vec<String> {
    std::fs::read_to_string(env.work().join("sizes"))
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect()
}

/// The chat scrolled past on every open, because the agent was made to repaint and prints
/// its whole chat to do so (fix-agy-reprint-on-open).
#[test]
fn opening_a_chat_at_its_own_size_leaves_the_agent_alone() {
    let mut env = MiniEnv::new("samesize");
    let session = start_agy(&mut env, REPRINT_STUB);
    Watcher::attach(&env, &session, 100, 30).wait_for_start("ready>", QUIET);
    let before = sizes(&env);

    let opened = Watcher::attach(&env, &session, 100, 30).output(QUIET);
    assert_eq!(sizes(&env), before, "no size change");
    assert_eq!(opened.matches("chat line 1 and").count(), 1, "one copy");
    assert_eq!(opened.matches("chat line 500 and").count(), 1);
    assert!(opened.contains("ready>"));
}

/// At another size the agent has to print again, and its viewers get the finished screen.
#[test]
fn a_reprint_reaches_viewers_finished() {
    let mut env = MiniEnv::new("reprint");
    let session = start_agy(&mut env, REPRINT_STUB);
    let mut desktop = Watcher::attach(&env, &session, 100, 30);
    desktop.wait_for_start("ready>", QUIET);

    let mut phone = Watcher::attach(&env, &session, 54, 40);
    let opened = phone.output(QUIET);
    assert_eq!(sizes(&env).last().map(String::as_str), Some("40 54"));
    assert_eq!(
        opened.matches("\x1b[3J").count(),
        1,
        "the finished screen, not the reprint and its erases: {} bytes",
        opened.len()
    );
    assert!(opened.contains("\x1b[?2026h"), "drawn in one go");
    assert!(
        opened.contains("\x1b[?u"),
        "the agent's question is passed on"
    );
    assert_eq!(opened.matches("ready>").count(), 2, "before and after");

    let seen = desktop.output(QUIET);
    assert_eq!(seen.matches("\x1b[3J").count(), 1);
    assert_eq!(seen.matches("chat line 500 and").count(), 1);

    // A resize and another device taking over are the same.
    phone.send(&Request::Resize { cols: 90, rows: 30 });
    let resized = phone.output(QUIET);
    assert_eq!(resized.matches("\x1b[3J").count(), 1);
    assert_eq!(resized.matches("chat line 500 and").count(), 1);
    desktop.output(QUIET);
    drop(phone);
    let back = desktop.output(QUIET);
    assert_eq!(sizes(&env).last().map(String::as_str), Some("30 100"));
    assert_eq!(back.matches("chat line 500 and").count(), 1);
}

/// An agent that never pauses still shows within about a second, with nothing lost.
#[test]
fn a_reprint_that_never_pauses_is_shown_after_a_second() {
    let mut env = MiniEnv::new("streams");
    let session = start_agy(
        &mut env,
        r#"trap 'printf "\033[2J\033[3J\033[Hreprinted\r\n"; exec awk "BEGIN { for (i = 1; i <= 200; i++) { printf \"answer %d.\r\n\", i; fflush(); system(\"sleep 0.01\") } while (1) system(\"sleep 1\") }"' WINCH
printf 'stub-ready\r\n'
while :; do sleep 0.1; done"#,
    );
    let mut viewer = Watcher::attach(&env, &session, 80, 24);
    viewer.wait_for_start("stub-ready", Duration::from_millis(400));
    viewer.send(&Request::Resize { cols: 70, rows: 24 });
    let started = Instant::now();
    viewer
        .reader
        .get_ref()
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut seen = String::new();
    while !seen.contains("reprinted") {
        if let Some(Frame::Output(bytes)) = read_frame(&mut viewer.reader).unwrap() {
            seen.push_str(&String::from_utf8_lossy(&bytes));
        }
    }
    let shown = started.elapsed();
    assert!(
        shown > Duration::from_millis(900) && shown < Duration::from_millis(2500),
        "after {shown:?}"
    );
    seen.push_str(&viewer.output(QUIET));
    for line in 1..=200 {
        assert_eq!(
            seen.matches(&format!("answer {line}.")).count(),
            1,
            "line {line}"
        );
    }
}
