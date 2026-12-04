//! End-to-end tests for `hq backup export/import` and `hq doctor` (`add-hq-backup-migration`).

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Command, Output};

use hq_signals::event::Agent;
use hq_signals::status::Status;
use hq_store::{Origin, SessionRow, Store};

const HQ: &str = env!("CARGO_BIN_EXE_hq");

struct BackupEnv {
    root: PathBuf,
}

impl BackupEnv {
    fn new(name: &str) -> Self {
        let root = PathBuf::from(format!("/tmp/hqbak-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for sub in ["src-data", "src-cfg", "dst-data", "dst-cfg", "stubs"] {
            std::fs::create_dir_all(root.join(sub)).unwrap();
        }
        BackupEnv { root }
    }

    fn run_hq(&self, data: &str, cfg: &str, args: &[&str]) -> Output {
        Command::new(HQ)
            .args(args)
            .env("HQ_DATA_DIR", self.root.join(data))
            .env("HQ_CONFIG_DIR", self.root.join(cfg))
            .env("HOME", self.root.join("home"))
            .env(
                "PATH",
                format!("{}:/usr/bin:/bin", self.root.join("stubs").display()),
            )
            .env("SHELL", "/nonexistent/shell")
            .env("HQ_SYSTEM_BIN_DIRS", "")
            .output()
            .unwrap()
    }
}

impl Drop for BackupEnv {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

#[test]
fn backup_export_import_remaps_paths_and_excludes_keys_by_default() {
    let env = BackupEnv::new("roundtrip");
    let src_data = env.root.join("src-data");
    let src_cfg = env.root.join("src-cfg");
    let archive = env.root.join("workspace.tar.gz");

    // Seed live DB, settings, custom theme, and a private pairing key.
    let store = Store::open(&src_data.join("state.db")).unwrap();
    store
        .insert(&SessionRow {
            id: "sess-1".into(),
            agent: Agent::Agy,
            cwd: "/Users/old/work/headquarter".into(),
            name: "hq".into(),
            agent_session_id: Some("conv-42".into()),
            status: Status::Working,
            needs_reason: None,
            created_at: 10,
            last_activity_at: 20,
            ended_at: None,
            origin: Origin::Hosted,
            sidebar_added_at: Some(10),
            group_id: None,
            owner_named: true,
            interrupted_at: None,
        })
        .unwrap();
    let gid = store.create_group("Projects", 15).unwrap();
    store.set_session_group("sess-1", Some(gid)).unwrap();
    store.add_device("peer-1", "Pixel", "phone", 30).unwrap();
    drop(store);

    std::fs::write(src_cfg.join("config.toml"), "theme = \"dark\"\n").unwrap();
    std::fs::create_dir_all(src_cfg.join("themes")).unwrap();
    std::fs::write(src_cfg.join("themes/ocean.toml"), "name = \"Ocean\"\n").unwrap();
    std::fs::write(src_data.join("remote.key"), b"fake-key-material").unwrap();
    std::fs::set_permissions(
        src_data.join("remote.key"),
        std::fs::Permissions::from_mode(0o600),
    )
    .unwrap();

    // 1. Default export excludes remote.key and paired devices.
    let out = env.run_hq(
        "src-data",
        "src-cfg",
        &["backup", "export", archive.to_str().unwrap()],
    );
    assert!(
        out.status.success(),
        "export failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("keys=excluded"), "{stdout}");

    // 2. Dry-run import verifies archive without writing destination files.
    let dry = env.run_hq(
        "dst-data",
        "dst-cfg",
        &[
            "backup",
            "import",
            archive.to_str().unwrap(),
            "--remap",
            "/Users/old=/home/new",
            "--dry-run",
        ],
    );
    assert!(
        dry.status.success(),
        "dry-run failed: {}",
        String::from_utf8_lossy(&dry.stderr)
    );
    assert!(!env.root.join("dst-data/state.db").exists());

    // 3. Real import remaps paths, restores config + theme, and leaves remote.key absent.
    let imp = env.run_hq(
        "dst-data",
        "dst-cfg",
        &[
            "backup",
            "import",
            archive.to_str().unwrap(),
            "--remap",
            "/Users/old=/home/new",
        ],
    );
    assert!(
        imp.status.success(),
        "import failed: {}",
        String::from_utf8_lossy(&imp.stderr)
    );
    assert!(!env.root.join("dst-data/remote.key").exists());
    assert_eq!(
        std::fs::read_to_string(env.root.join("dst-cfg/config.toml")).unwrap(),
        "theme = \"dark\"\n"
    );
    assert_eq!(
        std::fs::read_to_string(env.root.join("dst-cfg/themes/ocean.toml")).unwrap(),
        "name = \"Ocean\"\n"
    );

    let restored = Store::open(&env.root.join("dst-data/state.db")).unwrap();
    let row = restored.get("sess-1").unwrap().unwrap();
    assert_eq!(row.cwd, "/home/new/work/headquarter");
    assert_eq!(row.status, Status::Inactive);
    assert_eq!(row.group_id, Some(gid));
    assert!(restored.devices().unwrap().is_empty());

    // 4. `hq doctor` passes on the restored workspace.
    let doc = env.run_hq("dst-data", "dst-cfg", &["doctor"]);
    assert!(
        doc.status.success(),
        "doctor failed: {}{}",
        String::from_utf8_lossy(&doc.stdout),
        String::from_utf8_lossy(&doc.stderr)
    );
    let doc_out = String::from_utf8_lossy(&doc.stdout);
    assert!(
        doc_out.contains("Session index: ok (1 sessions, 1 groups"),
        "{doc_out}"
    );
}

#[test]
fn backup_include_keys_restores_key_with_private_permissions() {
    let env = BackupEnv::new("keys");
    let src_data = env.root.join("src-data");
    let archive = env.root.join("with-keys.tar.gz");

    let store = Store::open(&src_data.join("state.db")).unwrap();
    store.add_device("peer-1", "Phone", "phone", 30).unwrap();
    drop(store);
    std::fs::write(src_data.join("remote.key"), b"test-private-bytes").unwrap();

    let out = env.run_hq(
        "src-data",
        "src-cfg",
        &[
            "backup",
            "export",
            archive.to_str().unwrap(),
            "--include-keys",
        ],
    );
    assert!(out.status.success());
    let archive_mode = std::fs::metadata(&archive).unwrap().permissions().mode() & 0o777;
    assert_eq!(archive_mode, 0o600);

    let imp = env.run_hq(
        "dst-data",
        "dst-cfg",
        &[
            "backup",
            "import",
            archive.to_str().unwrap(),
            "--include-keys",
        ],
    );
    assert!(imp.status.success());
    let restored_key = env.root.join("dst-data/remote.key");
    assert_eq!(std::fs::read(&restored_key).unwrap(), b"test-private-bytes");
    let key_mode = std::fs::metadata(&restored_key)
        .unwrap()
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(key_mode, 0o600);
}

#[test]
fn backup_import_rejects_tampered_archive_and_refuses_overwrite_without_force() {
    let env = BackupEnv::new("safety");
    let src_data = env.root.join("src-data");
    let src_cfg = env.root.join("src-cfg");
    let archive = env.root.join("good.tar.gz");

    let store = Store::open(&src_data.join("state.db")).unwrap();
    drop(store);
    std::fs::write(src_cfg.join("config.toml"), "theme = \"light\"\n").unwrap();

    let exp = env.run_hq(
        "src-data",
        "src-cfg",
        &["backup", "export", archive.to_str().unwrap()],
    );
    assert!(exp.status.success());

    // Refuse overwrite when destination already has state.db without --force.
    let existing = Store::open(&env.root.join("dst-data/state.db")).unwrap();
    drop(existing);
    let refused = env.run_hq(
        "dst-data",
        "dst-cfg",
        &["backup", "import", archive.to_str().unwrap()],
    );
    assert!(!refused.status.success());
    let stderr = String::from_utf8_lossy(&refused.stderr);
    assert!(stderr.contains("--force"), "{stderr}");

    // Tamper config.toml inside archive so its SHA-256 no longer matches manifest.json.
    let tamper_dir = env.root.join("tamper");
    std::fs::create_dir_all(&tamper_dir).unwrap();
    let untar = Command::new("tar")
        .args([
            "-xzf",
            archive.to_str().unwrap(),
            "-C",
            tamper_dir.to_str().unwrap(),
        ])
        .status()
        .unwrap();
    assert!(untar.success());
    std::fs::write(tamper_dir.join("config.toml"), "theme = \"evil\"\n").unwrap();
    let bad_archive = env.root.join("tampered.tar.gz");
    let retar = Command::new("tar")
        .args([
            "-czf",
            bad_archive.to_str().unwrap(),
            "-C",
            tamper_dir.to_str().unwrap(),
            "manifest.json",
            "state.db",
            "config.toml",
        ])
        .status()
        .unwrap();
    assert!(retar.success());

    let rejected = env.run_hq(
        "dst-data",
        "dst-cfg",
        &["backup", "import", bad_archive.to_str().unwrap(), "--force"],
    );
    assert!(!rejected.status.success());
    let bad_stderr = String::from_utf8_lossy(&rejected.stderr);
    assert!(bad_stderr.contains("checksum mismatch"), "{bad_stderr}");
}
