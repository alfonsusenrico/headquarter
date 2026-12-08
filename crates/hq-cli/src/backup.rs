//! Workspace backup/migration (`hq backup export` / `hq backup import`) and machine health
//! diagnostics (`hq doctor`), keeping agent home folders untouched (`add-hq-backup-migration`).

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{DirBuilder, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::net::UnixStream;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use clap::Subcommand;
use hq_daemon::paths::HostPaths;
use hq_store::backup::{
    clear_remote_devices, export_snapshot, inspect_db, remap_cwds, sha256_file,
};
use serde::{Deserialize, Serialize};

const MANIFEST_VERSION: u32 = 1;
const REMOTE_KEY_NAME: &str = "remote.key";
const DOCTOR_HELP_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Subcommand)]
pub enum BackupCommand {
    /// Export Headquarter's SQLite index, config, and custom themes into a `.tar.gz` archive.
    /// Excludes pairing keys and paired devices by default unless `--include-keys` is passed.
    Export {
        /// Output `.tar.gz` archive path.
        output: PathBuf,
        /// Include the host's private pairing key and paired devices list (sensitive).
        #[arg(long)]
        include_keys: bool,
    },
    /// Import a `.tar.gz` backup into this machine's Headquarter data and config folders.
    Import {
        /// Backup `.tar.gz` archive to restore.
        archive: PathBuf,
        /// Remap stored session folder prefixes (`OLD=NEW`); may be passed multiple times.
        #[arg(long = "remap", value_name = "OLD=NEW")]
        remaps: Vec<String>,
        /// Also restore the private pairing key if present in the archive.
        #[arg(long)]
        include_keys: bool,
        /// Verify the archive and report what would change without writing files.
        #[arg(long)]
        dry_run: bool,
        /// Overwrite existing `state.db` / `config.toml` when the target directory is not empty.
        #[arg(long)]
        force: bool,
    },
}

#[derive(Debug, Serialize, Deserialize)]
struct Manifest {
    schema_version: u32,
    headquarter_version: String,
    created_at: String,
    includes_keys: bool,
    files: BTreeMap<String, String>,
}

struct StagingDir(PathBuf);

impl StagingDir {
    fn create(label: &str) -> Result<Self> {
        let stamp = jiff::Timestamp::now().as_nanosecond();
        let path =
            std::env::temp_dir().join(format!("hq-backup-{label}-{}-{stamp}", std::process::id()));
        DirBuilder::new()
            .mode(0o700)
            .create(&path)
            .with_context(|| format!("cannot create staging folder {}", path.display()))?;
        Ok(StagingDir(path))
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for StagingDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub fn run_backup(paths: &HostPaths, action: BackupCommand) -> Result<ExitCode> {
    match action {
        BackupCommand::Export {
            output,
            include_keys,
        } => export(paths, &output, include_keys),
        BackupCommand::Import {
            archive,
            remaps,
            include_keys,
            dry_run,
            force,
        } => import(paths, &archive, &remaps, include_keys, dry_run, force),
    }
}

fn export(paths: &HostPaths, output: &Path, include_keys: bool) -> Result<ExitCode> {
    let stage = StagingDir::create("export")?;
    let mut files = BTreeMap::new();

    let mut stats = hq_store::backup::SnapshotStats::default();
    if paths.database.is_file() {
        let staged_db = stage.path().join("state.db");
        stats = export_snapshot(&paths.database, &staged_db, include_keys)
            .context("failed to export SQLite snapshot")?;
        files.insert("state.db".to_owned(), sha256_file(&staged_db)?);
    }

    let mut config_included = false;
    if let Some(config_path) = hq_config::settings_path()
        && config_path.is_file()
    {
        let staged_cfg = stage.path().join("config.toml");
        std::fs::copy(&config_path, &staged_cfg)?;
        files.insert("config.toml".to_owned(), sha256_file(&staged_cfg)?);
        config_included = true;
    }

    let mut themes_count = 0usize;
    if let Some(themes_dir) = hq_config::themes::themes_dir()
        && themes_dir.is_dir()
    {
        let staged_themes = stage.path().join("themes");
        for entry in std::fs::read_dir(&themes_dir)?.flatten() {
            let path = entry.path();
            if path.is_file() && path.extension().is_some_and(|ext| ext == "toml") {
                let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                if !is_safe_theme_name(name) {
                    continue;
                }
                std::fs::create_dir_all(&staged_themes)?;
                let dst = staged_themes.join(name);
                std::fs::copy(&path, &dst)?;
                files.insert(format!("themes/{name}"), sha256_file(&dst)?);
                themes_count += 1;
            }
        }
    }

    let mut keys_included = false;
    if include_keys {
        let key_path = paths.dir.join(REMOTE_KEY_NAME);
        if key_path.is_file() {
            let staged_key = stage.path().join(REMOTE_KEY_NAME);
            copy_private_file(&key_path, &staged_key)?;
            files.insert(REMOTE_KEY_NAME.to_owned(), sha256_file(&staged_key)?);
            keys_included = true;
        }
    }

    if files.is_empty() {
        bail!("nothing to export in {}", paths.dir.display());
    }

    let manifest = Manifest {
        schema_version: MANIFEST_VERSION,
        headquarter_version: env!("CARGO_PKG_VERSION").to_owned(),
        created_at: jiff::Timestamp::now().to_string(),
        includes_keys: keys_included,
        files: files.clone(),
    };
    let manifest_path = stage.path().join("manifest.json");
    std::fs::write(&manifest_path, serde_json::to_vec_pretty(&manifest)?)?;

    if let Some(parent) = output.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)?;
    }
    let abs_output = absolutize(output)?;
    // When exporting private keys, build the archive inside the 0700 staging folder and
    // pre-create the destination with 0600 so key material is never briefly world-readable.
    let tar_target = if keys_included {
        stage.path().join(".archive.tar.gz")
    } else {
        abs_output.clone()
    };

    let mut tar_args: Vec<String> = vec![
        "-czf".into(),
        tar_target.to_string_lossy().into_owned(),
        "-C".into(),
        stage.path().to_string_lossy().into_owned(),
        "manifest.json".into(),
    ];
    for rel in files.keys() {
        tar_args.push(rel.clone());
    }
    let status = Command::new("tar")
        .args(&tar_args)
        .status()
        .context("failed to run `tar`")?;
    if !status.success() {
        bail!("`tar` failed while creating {}", output.display());
    }
    if keys_included {
        copy_private_file(&tar_target, &abs_output)?;
        eprintln!(
            "Warning: {} contains your private pairing key; keep it private and delete it after migration.",
            output.display()
        );
    }

    println!(
        "Exported backup to {} ({} sessions, {} groups, {} custom themes, config={}, keys={}).",
        output.display(),
        stats.sessions,
        stats.groups,
        themes_count,
        if config_included { "yes" } else { "no" },
        if keys_included {
            "included"
        } else {
            "excluded"
        }
    );
    Ok(ExitCode::SUCCESS)
}

fn import(
    paths: &HostPaths,
    archive: &Path,
    remap_specs: &[String],
    include_keys: bool,
    dry_run: bool,
    force: bool,
) -> Result<ExitCode> {
    if !archive.is_file() {
        bail!("backup archive not found: {}", archive.display());
    }
    let remaps = parse_remaps(remap_specs)?;

    if !dry_run && UnixStream::connect(&paths.control_socket).is_ok() {
        bail!(
            "a Headquarter host is running in {}; stop it first with `hq stop --yes` before importing",
            paths.dir.display()
        );
    }

    let abs_archive = absolutize(archive)?;
    // Inspect entry types before extraction so symlinks, hardlinks, FIFOs, and device nodes
    // are rejected before `tar -xzf` touches disk.
    let verbose_list = Command::new("tar")
        .args(["-tvzf"])
        .arg(&abs_archive)
        .output()
        .context("failed to inspect backup archive types with `tar`")?;
    if !verbose_list.status.success() {
        bail!(
            "could not read {}: {}",
            archive.display(),
            String::from_utf8_lossy(&verbose_list.stderr).trim()
        );
    }
    validate_archive_types(&String::from_utf8_lossy(&verbose_list.stdout))?;

    let list = Command::new("tar")
        .args(["-tzf"])
        .arg(&abs_archive)
        .output()
        .context("failed to inspect backup archive with `tar`")?;
    if !list.status.success() {
        bail!(
            "could not read {}: {}",
            archive.display(),
            String::from_utf8_lossy(&list.stderr).trim()
        );
    }
    let members: Vec<String> = String::from_utf8_lossy(&list.stdout)
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect();
    validate_archive_members(&members)?;

    let stage = StagingDir::create("import")?;
    let extract = Command::new("tar")
        .args(["-xzf"])
        .arg(&abs_archive)
        .arg("-C")
        .arg(stage.path())
        .status()
        .context("failed to extract backup archive")?;
    if !extract.success() {
        bail!("`tar` failed extracting {}", archive.display());
    }

    let manifest_path = stage.path().join("manifest.json");
    if !is_regular_file_no_follow(&manifest_path) {
        bail!("archive is missing regular file manifest.json");
    }
    let manifest_text =
        std::fs::read_to_string(&manifest_path).context("archive is missing manifest.json")?;
    let manifest: Manifest =
        serde_json::from_str(&manifest_text).context("invalid manifest.json")?;
    if manifest.schema_version != MANIFEST_VERSION {
        bail!(
            "unsupported backup schema version {} (expected {MANIFEST_VERSION})",
            manifest.schema_version
        );
    }

    // Verify every extracted file on disk is a regular file (never a symlink) and is declared
    // in manifest.json so un-manifested files cannot bypass SHA-256 verification.
    let extracted_files = collect_staged_regular_files(stage.path())?;
    for rel in &extracted_files {
        if rel != "manifest.json" && !manifest.files.contains_key(rel) {
            bail!("archive contains unexpected un-manifested file `{rel}`");
        }
    }

    for (rel, expected_sha) in &manifest.files {
        if !is_allowed_entry(rel) {
            bail!("manifest lists disallowed entry `{rel}`");
        }
        let path = stage.path().join(rel);
        if !is_regular_file_no_follow(&path) {
            bail!("archive is missing regular file `{rel}` listed in manifest.json");
        }
        let actual_sha = sha256_file(&path)?;
        if &actual_sha != expected_sha {
            bail!("checksum mismatch for `{rel}` (archive may be corrupted or modified)");
        }
    }

    let has_db = manifest.files.contains_key("state.db");
    let themes_count = manifest
        .files
        .keys()
        .filter(|rel| rel.starts_with("themes/"))
        .count();
    let has_config = manifest.files.contains_key("config.toml");
    let has_key = manifest.files.contains_key(REMOTE_KEY_NAME);
    let restore_key = has_key && include_keys;

    let staged_db = stage.path().join("state.db");
    let mut remapped_count = 0usize;
    let stats = if has_db {
        let mut stats = inspect_db(&staged_db).context("SQLite backup failed integrity check")?;
        if !restore_key {
            let cleared = clear_remote_devices(&staged_db)
                .context("failed to strip paired devices from staged backup")?;
            stats.devices = stats.devices.saturating_sub(cleared);
        }
        remapped_count = remap_cwds(&staged_db, &remaps)?;
        Some(stats)
    } else {
        None
    };

    if dry_run {
        println!(
            "Dry run OK for {} (Headquarter {}, sessions={}, groups={}, remapped={}, config={}, themes={}, key={}).",
            archive.display(),
            manifest.headquarter_version,
            stats.map_or(0, |s| s.sessions),
            stats.map_or(0, |s| s.groups),
            remapped_count,
            if has_config { "yes" } else { "no" },
            themes_count,
            if restore_key {
                "would restore"
            } else if has_key {
                "present (pass --include-keys to restore)"
            } else {
                "not in archive"
            }
        );
        return Ok(ExitCode::SUCCESS);
    }

    ensure_private_dir(&paths.dir)?;
    let _host_lock = acquire_import_lock(paths)?;

    if !force {
        let mut existing = Vec::new();
        if has_db && paths.database.exists() {
            existing.push(paths.database.display().to_string());
        }
        if has_config
            && let Some(cfg_dest) = hq_config::settings_path()
            && cfg_dest.exists()
        {
            existing.push(cfg_dest.display().to_string());
        }
        if themes_count > 0
            && let Some(themes_dest) = hq_config::themes::themes_dir()
        {
            for rel in manifest
                .files
                .keys()
                .filter(|rel| rel.starts_with("themes/"))
            {
                let name = rel.trim_start_matches("themes/");
                let dest = themes_dest.join(name);
                if dest.exists() {
                    existing.push(dest.display().to_string());
                }
            }
        }
        if restore_key {
            let dest_key = paths.dir.join(REMOTE_KEY_NAME);
            if dest_key.exists() {
                existing.push(dest_key.display().to_string());
            }
        }
        if !existing.is_empty() {
            bail!(
                "{} already exists; pass `--force` to overwrite (back up first with `hq backup export`)",
                existing.join(", ")
            );
        }
    }

    if has_db {
        // Copy to a sibling temp file first and rename atomically so an interrupted copy never
        // truncates the live database; remove stale WAL/SHM sidecars only after rename.
        let tmp_db = paths
            .dir
            .join(format!(".state.db.import-{}.tmp", std::process::id()));
        std::fs::copy(&staged_db, &tmp_db)?;
        if let Err(error) = std::fs::rename(&tmp_db, &paths.database) {
            let _ = std::fs::remove_file(&tmp_db);
            return Err(error.into());
        }
        let _ = std::fs::remove_file(paths.dir.join("state.db-wal"));
        let _ = std::fs::remove_file(paths.dir.join("state.db-shm"));
    }

    if has_config && let Some(cfg_dest) = hq_config::settings_path() {
        if let Some(parent) = cfg_dest.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::copy(stage.path().join("config.toml"), &cfg_dest)?;
    }

    if themes_count > 0
        && let Some(themes_dest) = hq_config::themes::themes_dir()
    {
        std::fs::create_dir_all(&themes_dest)?;
        for rel in manifest
            .files
            .keys()
            .filter(|rel| rel.starts_with("themes/"))
        {
            let name = rel.trim_start_matches("themes/");
            std::fs::copy(stage.path().join(rel), themes_dest.join(name))?;
        }
    }

    if restore_key {
        let dest_key = paths.dir.join(REMOTE_KEY_NAME);
        copy_private_file(&stage.path().join(REMOTE_KEY_NAME), &dest_key)?;
    }

    println!(
        "Imported backup from {} into {} ({} sessions, {} groups, {} paths remapped, {} themes, key={}).",
        archive.display(),
        paths.dir.display(),
        stats.map_or(0, |s| s.sessions),
        stats.map_or(0, |s| s.groups),
        remapped_count,
        themes_count,
        if restore_key { "restored" } else { "skipped" }
    );
    Ok(ExitCode::SUCCESS)
}

/// Read-only machine health check (`hq doctor`): host daemon state, data/config paths,
/// SQLite quick_check, login-shell PATH, and installed agent CLI `--help` contracts.
pub fn run_doctor(paths: &HostPaths) -> Result<ExitCode> {
    let mut healthy = true;
    println!("Headquarter doctor (hq {})", env!("CARGO_PKG_VERSION"));
    println!("  Data folder:   {}", paths.dir.display());
    let discovered = crate::agents::discover();
    if let Some(cfg) = hq_config::settings_path() {
        match &discovered.settings_error {
            Some(error) => {
                println!("  Config file:   {} (INVALID: {error})", cfg.display());
                healthy = false;
            }
            None => println!(
                "  Config file:   {} ({})",
                cfg.display(),
                if cfg.is_file() { "present" } else { "defaults" }
            ),
        }
    }

    let running = UnixStream::connect(&paths.control_socket).is_ok();
    println!(
        "  Host daemon:   {}",
        if running { "running" } else { "stopped" }
    );

    if paths.database.is_file() {
        match inspect_db(&paths.database) {
            Ok(stats) => println!(
                "  Session index: ok ({} sessions, {} groups, {} paired devices)",
                stats.sessions, stats.groups, stats.devices
            ),
            Err(error) => {
                println!("  Session index: FAILED ({error})");
                healthy = false;
            }
        }
    } else {
        println!("  Session index: not created yet");
    }

    println!(
        "  Login PATH:    {}",
        match discovered.login_shell {
            crate::agents::LoginShell::Read => "captured",
            crate::agents::LoginShell::Unavailable => "unavailable (using process PATH)",
            crate::agents::LoginShell::Skipped => "skipped (disabled in settings)",
        }
    );
    println!("  Agents:");
    for report in &discovered.reports {
        let Some(path) = report.used_path() else {
            println!("    - {:<8} not installed", report.agent.id);
            continue;
        };
        let version = report.version.as_deref().unwrap_or("unknown");
        let missing = check_required_flags(report.agent.id, path);
        if missing.is_empty() {
            println!(
                "    - {:<8} ok ({version}, {})",
                report.agent.id,
                path.display()
            );
        } else {
            println!(
                "    - {:<8} contract warning: missing flags {:?} ({version}, {})",
                report.agent.id,
                missing,
                path.display()
            );
            healthy = false;
        }
    }

    Ok(if healthy {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

fn check_required_flags(agent_id: &str, binary: &Path) -> Vec<&'static str> {
    let required: &[&str] = match agent_id {
        "claude" => &[
            "--settings",
            "--setting-sources",
            "--session-id",
            "--resume",
        ],
        "codex" => &["-c", "resume"],
        "agy" => &["--conversation"],
        _ => &[],
    };
    if required.is_empty() {
        return Vec::new();
    }
    let Some(text) = run_help_with_timeout(binary, DOCTOR_HELP_TIMEOUT) else {
        return required.to_vec();
    };
    required
        .iter()
        .copied()
        .filter(|flag| !has_help_flag(&text, flag))
        .collect()
}

fn run_help_with_timeout(binary: &Path, timeout: Duration) -> Option<String> {
    let mut cmd = Command::new(binary);
    cmd.arg("--help")
        .env("PATH", hq_discovery::shell::agent_path(binary))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for marker in hq_signals::adapters::PARENT_SESSION_MARKERS {
        cmd.env_remove(marker);
    }
    let mut child = cmd.spawn().ok()?;
    let stdout = child.stdout.take()?;
    let stderr = child.stderr.take()?;
    let out_thread = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = std::io::Read::read_to_end(&mut std::io::BufReader::new(stdout), &mut buf);
        buf
    });
    let err_thread = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = std::io::Read::read_to_end(&mut std::io::BufReader::new(stderr), &mut buf);
        buf
    });
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(20));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    let out = out_thread.join().unwrap_or_default();
    let err = err_thread.join().unwrap_or_default();
    Some(format!(
        "{}\n{}",
        String::from_utf8_lossy(&out),
        String::from_utf8_lossy(&err)
    ))
}

fn has_help_flag(help: &str, flag: &str) -> bool {
    help.split(|ch: char| {
        ch.is_whitespace()
            || matches!(
                ch,
                ',' | '[' | ']' | '|' | '(' | ')' | '=' | ':' | '<' | '>'
            )
    })
    .any(|token| token == flag)
}

fn ensure_private_dir(dir: &Path) -> Result<()> {
    if !dir.exists() {
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)
            .with_context(|| format!("cannot create {}", dir.display()))?;
    }
    Ok(())
}

fn acquire_import_lock(paths: &HostPaths) -> Result<std::fs::File> {
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .mode(0o600)
        .open(&paths.lock)
        .with_context(|| format!("cannot open host lock {}", paths.lock.display()))?;
    match lock.try_lock() {
        Ok(()) => Ok(lock),
        Err(std::fs::TryLockError::WouldBlock) => bail!(
            "a Headquarter host is running or stopping in {}; stop it first with `hq stop --yes` before importing",
            paths.dir.display()
        ),
        Err(std::fs::TryLockError::Error(error)) => Err(error.into()),
    }
}

fn copy_private_file(src: &Path, dst: &Path) -> Result<()> {
    let data = std::fs::read(src)?;
    let mut file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(dst)?;
    file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    file.write_all(&data)?;
    Ok(())
}

fn is_regular_file_no_follow(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_file())
}

fn validate_archive_types(verbose_output: &str) -> Result<()> {
    for line in verbose_output.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        match trimmed.as_bytes().first().copied() {
            Some(b'-' | b'd') => {}
            _ => bail!("refusing non-regular archive entry (symlink or special file): `{trimmed}`"),
        }
    }
    Ok(())
}

fn collect_staged_regular_files(root: &Path) -> Result<BTreeSet<String>> {
    let mut found = BTreeSet::new();
    walk_staged(root, root, &mut found)?;
    Ok(found)
}

fn walk_staged(root: &Path, dir: &Path, out: &mut BTreeSet<String>) -> Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let meta = std::fs::symlink_metadata(&path)?;
        let rel = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .to_string_lossy()
            .into_owned();
        if meta.file_type().is_symlink() {
            bail!("refusing symlink `{rel}` inside backup archive");
        }
        if meta.file_type().is_dir() {
            if rel != "themes" {
                bail!("refusing unexpected directory `{rel}` inside backup archive");
            }
            walk_staged(root, &path, out)?;
        } else if meta.file_type().is_file() {
            out.insert(rel);
        } else {
            bail!("refusing special file `{rel}` inside backup archive");
        }
    }
    Ok(())
}

fn parse_remaps(specs: &[String]) -> Result<Vec<(String, String)>> {
    let mut remaps = Vec::with_capacity(specs.len());
    for spec in specs {
        let Some((old, new)) = spec.split_once('=') else {
            bail!("invalid `--remap {spec}` (expected OLD=NEW)");
        };
        if old.is_empty() || new.is_empty() {
            bail!("invalid `--remap {spec}` (both OLD and NEW must be non-empty)");
        }
        remaps.push((old.to_owned(), new.to_owned()));
    }
    Ok(remaps)
}

fn absolutize(path: &Path) -> Result<PathBuf> {
    if path.is_absolute() {
        Ok(path.to_path_buf())
    } else {
        Ok(std::env::current_dir()?.join(path))
    }
}

fn validate_archive_members(members: &[String]) -> Result<()> {
    if !members
        .iter()
        .any(|m| m.trim_start_matches("./") == "manifest.json")
    {
        bail!("archive is not a Headquarter backup (missing manifest.json)");
    }
    for raw in members {
        let normalized = raw.trim_start_matches("./");
        if normalized.is_empty() || normalized == "themes/" || normalized == "themes" {
            continue;
        }
        if !is_allowed_entry(normalized) && normalized != "manifest.json" {
            bail!("refusing archive entry `{raw}` outside Headquarter backup layout");
        }
    }
    Ok(())
}

fn is_allowed_entry(rel: &str) -> bool {
    let path = Path::new(rel);
    if path.is_absolute()
        || path.components().any(|c| {
            matches!(
                c,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        })
    {
        return false;
    }
    if matches!(rel, "state.db" | "config.toml" | "remote.key") {
        return true;
    }
    if let Some(name) = rel.strip_prefix("themes/") {
        return is_safe_theme_name(name);
    }
    false
}

fn is_safe_theme_name(name: &str) -> bool {
    !name.is_empty()
        && !name.contains('/')
        && !name.contains('\\')
        && !name.starts_with('.')
        && name.ends_with(".toml")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn archive_member_validation_blocks_traversal_and_unknown_files() {
        assert!(
            validate_archive_members(&[
                "manifest.json".into(),
                "state.db".into(),
                "config.toml".into(),
                "themes/ocean.toml".into(),
            ])
            .is_ok()
        );
        assert!(
            validate_archive_members(&["manifest.json".into(), "../etc/passwd".into(),]).is_err()
        );
        assert!(validate_archive_members(&["manifest.json".into(), "/tmp/evil".into(),]).is_err());
        assert!(
            validate_archive_members(&["manifest.json".into(), "themes/nested/bad.toml".into(),])
                .is_err()
        );
        assert!(validate_archive_members(&["state.db".into()]).is_err());
    }

    #[test]
    fn parse_remaps_validates_old_equals_new() {
        assert_eq!(
            parse_remaps(&["/Users/old=/home/new".into()]).unwrap(),
            vec![("/Users/old".into(), "/home/new".into())]
        );
        assert!(parse_remaps(&["no-equals".into()]).is_err());
        assert!(parse_remaps(&["=/home/new".into()]).is_err());
    }
}
