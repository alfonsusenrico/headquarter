//! End-to-end integration tests for Protocol 18:
//! - 5,000-session chunked `Request::List` streaming cleanly under `MAX_PAYLOAD`
//! - Host-reported `folder_exists` + moved-folder relocation for Codex/agy vs path-locked Claude
//! - Configured `[agents.<id>] extra_args` persisted across initial start and resume.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use hq_client::{Client, Host, HostPaths, SessionFeed};
use hq_protocol::{ErrorCode, Request, Response};
use hq_signals::event::Agent;
use hq_signals::status::Status;
use hq_store::{Origin, SessionRow, Store};

const HQ: &str = env!("CARGO_BIN_EXE_hq");

struct ProtoEnv {
    root: PathBuf,
    paths: HostPaths,
    config_dir: PathBuf,
    stubs: PathBuf,
    work_a: PathBuf,
    work_b: PathBuf,
    daemon: Option<Child>,
}

impl ProtoEnv {
    fn new(label: &str) -> Self {
        let root = PathBuf::from(format!("/tmp/hq-p18-{}-{label}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let data_dir = root.join("data");
        let config_dir = root.join("config");
        let stubs = root.join("stubs");
        let work_a = root.join("work-a");
        let work_b = root.join("work-b");
        for dir in [&data_dir, &config_dir, &stubs, &work_a, &work_b] {
            std::fs::create_dir_all(dir).unwrap();
        }
        ProtoEnv {
            paths: HostPaths::in_dir(data_dir),
            root,
            config_dir,
            stubs,
            work_a,
            work_b,
            daemon: None,
        }
    }

    fn write_stub(&self, name: &str, body: &str) -> PathBuf {
        let path = self.stubs.join(name);
        std::fs::write(&path, body).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    fn start_daemon(&mut self) {
        let child = Command::new(HQ)
            .arg("daemon")
            .env("HQ_DATA_DIR", &self.paths.dir)
            .env("HQ_CONFIG_DIR", &self.config_dir)
            .env("HOME", self.root.join("home"))
            .env("HQ_SYSTEM_BIN_DIRS", "")
            .env("SHELL", "/nonexistent/shell")
            .env("PATH", format!("{}:/usr/bin:/bin", self.stubs.display()))
            .env("HQ_USAGE_INTERVAL_SECS", "3600")
            .env("HQ_HISTORY_INTERVAL_SECS", "3600")
            .env("HQ_AGENT_CHECK_SECS", "3600")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        self.daemon = Some(child);
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            if Client::connect(&self.paths).is_ok() {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("host daemon did not become ready in time");
    }

    fn host(&self) -> Host {
        Host::Local(self.paths.clone())
    }
}

impl Drop for ProtoEnv {
    fn drop(&mut self) {
        let _ = hq_client::stop_host(&self.paths);
        if let Some(mut child) = self.daemon.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

#[test]
fn five_thousand_sessions_stream_via_chunked_list_without_hitting_max_payload() {
    let mut env = ProtoEnv::new("scale5k");
    let existing = env.work_a.to_string_lossy().into_owned();
    let missing = env
        .root
        .join("does-not-exist")
        .to_string_lossy()
        .into_owned();

    // Seed 5,000 sessions and 2 groups directly into SQLite before starting the host.
    let store = Store::open(&env.paths.database).unwrap();
    let g1 = store.create_group("Core", 1).unwrap();
    let g2 = store.create_group("Tools", 2).unwrap();
    for i in 0..5_000usize {
        store
            .insert(&SessionRow {
                id: format!("s-{i:05}"),
                agent: Agent::Codex,
                cwd: if i.is_multiple_of(100) {
                    missing.clone()
                } else {
                    existing.clone()
                },
                name: format!("codex-{i}"),
                agent_session_id: Some(format!("conv-{i:05}")),
                status: Status::Inactive,
                needs_reason: None,
                created_at: 1_700_000_000_000 + i as u64,
                last_activity_at: 1_700_000_100_000 + i as u64,
                ended_at: Some(1_700_000_100_000 + i as u64),
                origin: Origin::Hosted,
                sidebar_added_at: (i < 5).then_some(1_700_000_000_000),
                group_id: match i {
                    0 => Some(g1),
                    1 => Some(g2),
                    _ => None,
                },
                owner_named: false,
                interrupted_at: None,
            })
            .unwrap();
    }
    drop(store);

    env.start_daemon();

    // 1. Raw protocol check: verify multiple `SessionsChunk` frames arrive cleanly.
    let mut raw = Client::connect(&env.paths).unwrap();
    let first = raw.request(&Request::List {}).unwrap();
    let mut chunks = 0usize;
    let mut seeded_raw = 0usize;
    match first {
        Response::SessionsChunk {
            sessions,
            groups,
            mut done,
        } => {
            chunks += 1;
            seeded_raw += sessions.iter().filter(|s| s.id.starts_with("s-")).count();
            assert_eq!(groups.len(), 2, "groups arrive in first chunk");
            while !done {
                match raw.next_response().unwrap() {
                    Response::SessionsChunk {
                        sessions: more,
                        done: chunk_done,
                        ..
                    } => {
                        chunks += 1;
                        seeded_raw += more.iter().filter(|s| s.id.starts_with("s-")).count();
                        done = chunk_done;
                    }
                    other => panic!("expected SessionsChunk, got {other:?}"),
                }
            }
        }
        other => panic!("expected SessionsChunk for 5,000 sessions, got {other:?}"),
    }
    assert!(chunks >= 25, "expected >= 25 chunks, got {chunks}");
    assert_eq!(seeded_raw, 5_000);

    // 2. High-level `hq_client::list` and `SessionFeed::open` reassemble all 5,000 + folder_exists.
    let (listed, groups) = hq_client::list(&env.host()).unwrap();
    let seeded_listed: Vec<_> = listed.iter().filter(|s| s.id.starts_with("s-")).collect();
    assert_eq!(seeded_listed.len(), 5_000);
    assert_eq!(groups.len(), 2);
    let moved_count = seeded_listed.iter().filter(|s| !s.folder_exists).count();
    assert_eq!(moved_count, 50, "50 of 5,000 sessions point at missing dir");

    let (_feed, catalog) = SessionFeed::open(&env.host(), false).unwrap();
    let seeded_feed = catalog
        .sessions
        .iter()
        .filter(|s| s.id.starts_with("s-"))
        .count();
    assert_eq!(seeded_feed, 5_000);
    assert_eq!(catalog.groups.len(), 2);
}

#[test]
fn moved_folder_relocates_codex_refuses_claude_and_applies_extra_args() {
    let mut env = ProtoEnv::new("moved-and-args");
    let args_log = env.root.join("codex-args.log");

    // Stub codex and claude: log argv and exit cleanly on EOF or wait briefly.
    let codex_script = format!(
        "#!/bin/sh\necho \"$@\" >> \"{}\"\nprintf '\\033]7501;state=done\\007'\nsleep 30\n",
        args_log.display()
    );
    let claude_script = "#!/bin/sh\nprintf '\\033]7501;state=done\\007'\nsleep 30\n";
    let codex_bin = env.write_stub("codex", &codex_script);
    let claude_bin = env.write_stub("claude", claude_script);

    std::fs::write(
        env.config_dir.join("config.toml"),
        format!(
            "[discovery]\nlogin_shell = false\n\n[agents.codex]\npath = \"{}\"\nextra_args = [\"--search\", \"--model\", \"o3\"]\n\n[agents.claude]\npath = \"{}\"\n",
            codex_bin.display(),
            claude_bin.display(),
        ),
    )
    .unwrap();

    env.start_daemon();
    let host = env.host();

    // 1. Start Codex and Claude in work_a; verify Codex receives configured extra_args.
    let codex = hq_client::create_session(&host, Agent::Codex, &env.work_a, None).unwrap();
    let claude = hq_client::create_session(&host, Agent::Claude, &env.work_a, None).unwrap();
    assert!(codex.folder_exists);

    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline && !args_log.exists() {
        std::thread::sleep(Duration::from_millis(50));
    }
    let first_args = std::fs::read_to_string(&args_log).unwrap();
    assert!(
        first_args.contains("--search --model o3"),
        "expected configured extra_args on create, got: {first_args}"
    );

    // 2. Kill both sessions, then remove work_a so both become moved-folder sessions.
    let mut client = Client::connect(&env.paths).unwrap();
    client
        .request(&Request::Kill {
            session: codex.id.clone(),
        })
        .unwrap();
    client
        .request(&Request::Kill {
            session: claude.id.clone(),
        })
        .unwrap();

    let wait_dead = Instant::now() + Duration::from_secs(5);
    loop {
        let (list, _) = hq_client::list(&host).unwrap();
        if list.iter().all(|s| !s.live) {
            break;
        }
        assert!(Instant::now() < wait_dead, "sessions did not stop");
        std::thread::sleep(Duration::from_millis(50));
    }

    std::fs::remove_dir_all(&env.work_a).unwrap();
    let (list, _) = hq_client::list(&host).unwrap();
    let codex_after = list.iter().find(|s| s.id == codex.id).unwrap();
    assert!(
        !codex_after.folder_exists,
        "host should flag missing folder"
    );

    // 3. Relocating Claude is refused clearly without touching ~/.claude.
    let claude_res = client
        .request(&Request::Resume {
            session: claude.id.clone(),
            term: None,
            cwd: Some(env.work_b.to_string_lossy().into_owned()),
        })
        .unwrap();
    match claude_res {
        Response::Error { code, message } => {
            assert_eq!(code, ErrorCode::BadRequest);
            assert!(
                message.contains("Claude Code ties conversations"),
                "{message}"
            );
        }
        other => panic!("expected BadRequest for Claude relocation, got {other:?}"),
    }

    // 4. Relocating Codex updates cwd, resumes live, and still passes configured extra_args!
    let _ = std::fs::remove_file(&args_log);
    let resumed = hq_client::resume_in_folder(&host, &codex.id, Some(&env.work_b)).unwrap();
    assert!(resumed.live);
    assert!(resumed.folder_exists);
    assert_eq!(
        Path::new(&resumed.cwd).canonicalize().unwrap(),
        env.work_b.canonicalize().unwrap()
    );

    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline && !args_log.exists() {
        std::thread::sleep(Duration::from_millis(50));
    }
    let resume_args = std::fs::read_to_string(&args_log).unwrap();
    assert!(
        resume_args.contains("--search --model o3"),
        "expected configured extra_args on resume too, got: {resume_args}"
    );
}
