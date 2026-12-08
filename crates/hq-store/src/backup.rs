//! Online SQLite snapshot export, integrity inspection, and `cwd` remapping for
//! `hq backup` (`add-hq-backup-migration` D1).

use std::io::Read;
use std::path::Path;

use rusqlite::{Connection, OpenFlags};
use sha2::{Digest, Sha256};

use crate::StoreError;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SnapshotStats {
    pub sessions: usize,
    pub groups: usize,
    pub devices: usize,
}

/// Writes a transactionally consistent standalone snapshot of `source_db` into `dest_db`
/// using SQLite's online `VACUUM INTO` (safe while `hq daemon` is live in WAL mode).
/// Resets non-inactive sessions to `inactive`, and removes paired `remote_devices` rows
/// unless `include_devices` is true.
pub fn export_snapshot(
    source_db: &Path,
    dest_db: &Path,
    include_devices: bool,
) -> Result<SnapshotStats, StoreError> {
    if dest_db.exists() {
        std::fs::remove_file(dest_db).map_err(|error| StoreError::Io(error.to_string()))?;
    }
    let source = Connection::open_with_flags(
        source_db,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    source.busy_timeout(std::time::Duration::from_secs(5))?;
    let dest_str = dest_db
        .to_str()
        .ok_or_else(|| StoreError::Io("backup path is not valid UTF-8".to_owned()))?;
    source.execute("VACUUM INTO ?1", [dest_str])?;
    drop(source);

    let dest = Connection::open(dest_db)?;
    dest.busy_timeout(std::time::Duration::from_secs(5))?;
    dest.pragma_update(None, "journal_mode", "DELETE")?;
    dest.execute(
        "UPDATE sessions SET status = 'inactive', needs_reason = NULL WHERE status != 'inactive'",
        [],
    )?;
    if !include_devices && table_exists(&dest, "remote_devices")? {
        dest.execute("DELETE FROM remote_devices", [])?;
    }
    verify_integrity(&dest)?;
    read_stats(&dest)
}

/// Removes all rows from `remote_devices` in `db_path` (when the table exists), used when
/// importing a `--include-keys` backup without `--include-keys` so no orphaned devices remain.
pub fn clear_remote_devices(db_path: &Path) -> Result<usize, StoreError> {
    let conn = Connection::open(db_path)?;
    conn.busy_timeout(std::time::Duration::from_secs(5))?;
    conn.pragma_update(None, "journal_mode", "DELETE")?;
    if !table_exists(&conn, "remote_devices")? {
        return Ok(0);
    }
    let deleted = conn.execute("DELETE FROM remote_devices", [])?;
    Ok(deleted)
}

/// Checks SQLite integrity (`PRAGMA quick_check`) and counts sessions, groups, and devices.
pub fn inspect_db(db_path: &Path) -> Result<SnapshotStats, StoreError> {
    let conn = Connection::open_with_flags(
        db_path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    conn.busy_timeout(std::time::Duration::from_secs(5))?;
    verify_integrity(&conn)?;
    read_stats(&conn)
}

/// Rewrites `sessions.cwd` prefixes matching any `(old, new)` pair in `remaps` (exact match
/// or directory prefix `old/...`). Returns the number of rows updated.
pub fn remap_cwds(db_path: &Path, remaps: &[(String, String)]) -> Result<usize, StoreError> {
    if remaps.is_empty() {
        return Ok(0);
    }
    let mut conn = Connection::open(db_path)?;
    conn.busy_timeout(std::time::Duration::from_secs(5))?;
    conn.pragma_update(None, "journal_mode", "DELETE")?;
    let tx = conn.transaction()?;
    let rows: Vec<(String, String)> = {
        let mut stmt = tx.prepare("SELECT id, cwd FROM sessions")?;
        let iter = stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        iter.collect::<Result<Vec<_>, _>>()?
    };
    let mut changed = 0usize;
    for (id, cwd) in rows {
        if let Some(updated) = apply_remaps(&cwd, remaps)
            && updated != cwd
        {
            tx.execute(
                "UPDATE sessions SET cwd = ?1 WHERE id = ?2",
                rusqlite::params![updated, id],
            )?;
            changed += 1;
        }
    }
    tx.commit()?;
    Ok(changed)
}

/// Applies the first matching `(old, new)` prefix remap to `path`.
pub fn apply_remaps(path: &str, remaps: &[(String, String)]) -> Option<String> {
    for (old, new) in remaps {
        let old_trimmed = old.trim_end_matches('/');
        let new_trimmed = new.trim_end_matches('/');
        if old_trimmed.is_empty() {
            continue;
        }
        if path == old_trimmed {
            return Some(if new_trimmed.is_empty() {
                "/".to_owned()
            } else {
                new_trimmed.to_owned()
            });
        }
        if let Some(rest) = path
            .strip_prefix(old_trimmed)
            .filter(|rest| rest.starts_with('/'))
        {
            return Some(format!("{new_trimmed}{rest}"));
        }
    }
    None
}

/// Lowercase hex SHA-256 digest of a file's contents.
pub fn sha256_file(path: &Path) -> std::io::Result<String> {
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 32 * 1024];
    loop {
        let count = file.read(&mut buf)?;
        if count == 0 {
            break;
        }
        hasher.update(&buf[..count]);
    }
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(hex, "{byte:02x}");
    }
    Ok(hex)
}

fn table_exists(conn: &Connection, table: &str) -> Result<bool, StoreError> {
    let exists: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1",
            [table],
            |row| row.get(0),
        )
        .ok();
    Ok(exists.is_some())
}

fn verify_integrity(conn: &Connection) -> Result<(), StoreError> {
    let check: String = conn.query_row("PRAGMA quick_check", [], |row| row.get(0))?;
    if check != "ok" {
        return Err(StoreError::Io(format!(
            "SQLite integrity check failed: {check}"
        )));
    }
    Ok(())
}

fn read_stats(conn: &Connection) -> Result<SnapshotStats, StoreError> {
    let sessions: i64 = conn
        .query_row("SELECT COUNT(*) FROM sessions", [], |row| row.get(0))
        .unwrap_or(0);
    let groups: i64 = conn
        .query_row("SELECT COUNT(*) FROM groups", [], |row| row.get(0))
        .unwrap_or(0);
    let devices: i64 = conn
        .query_row("SELECT COUNT(*) FROM remote_devices", [], |row| row.get(0))
        .unwrap_or(0);
    Ok(SnapshotStats {
        sessions: usize::try_from(sessions).unwrap_or(0),
        groups: usize::try_from(groups).unwrap_or(0),
        devices: usize::try_from(devices).unwrap_or(0),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Origin, SessionRow, Store};
    use hq_signals::event::Agent;
    use hq_signals::status::Status;

    #[test]
    fn export_snapshot_and_remap_cwds_preserve_metadata_and_drop_devices_by_default() {
        let dir = std::env::temp_dir().join(format!("hq-store-backup-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("state.db");
        let dst = dir.join("exported.db");

        let store = Store::open(&src).unwrap();
        store
            .insert(&SessionRow {
                id: "s1".into(),
                agent: Agent::Codex,
                cwd: "/Users/alice/projects/api".into(),
                name: "api".into(),
                agent_session_id: Some("conv-1".into()),
                status: Status::Working,
                needs_reason: None,
                created_at: 100,
                last_activity_at: 100,
                ended_at: None,
                origin: Origin::Hosted,
                sidebar_added_at: Some(100),
                group_id: None,
                owner_named: true,
                interrupted_at: None,
            })
            .unwrap();
        let grp_id = store.create_group("Work", 150).unwrap();
        store.set_session_group("s1", Some(grp_id)).unwrap();
        store.add_device("dev-1", "Phone", "phone", 200).unwrap();

        // Default export strips paired devices and marks working sessions inactive.
        let stats = export_snapshot(&src, &dst, false).unwrap();
        assert_eq!(
            stats,
            SnapshotStats {
                sessions: 1,
                groups: 1,
                devices: 0,
            }
        );
        let remapped =
            remap_cwds(&dst, &[("/Users/alice".to_owned(), "/home/bob".to_owned())]).unwrap();
        assert_eq!(remapped, 1);

        let restored = Store::open(&dst).unwrap();
        let row = restored.get("s1").unwrap().unwrap();
        assert_eq!(row.cwd, "/home/bob/projects/api");
        assert_eq!(row.status, Status::Inactive);
        assert_eq!(row.group_id, Some(grp_id));
        assert!(restored.devices().unwrap().is_empty());

        // With include_devices = true, paired devices remain.
        let dst_keys = dir.join("exported-keys.db");
        let stats_keys = export_snapshot(&src, &dst_keys, true).unwrap();
        assert_eq!(stats_keys.devices, 1);

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn apply_remaps_requires_path_boundary() {
        let remaps = vec![("/Users/alice".to_owned(), "/home/bob".to_owned())];
        assert_eq!(
            apply_remaps("/Users/alice", &remaps).as_deref(),
            Some("/home/bob")
        );
        assert_eq!(
            apply_remaps("/Users/alice/work", &remaps).as_deref(),
            Some("/home/bob/work")
        );
        assert_eq!(
            apply_remaps("/Users/alice2/work", &remaps),
            None,
            "must not match partial directory name"
        );
    }
}
