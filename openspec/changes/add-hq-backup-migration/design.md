# Design

## D1. Safe live SQLite snapshot (`hq-store::backup`)
- `export_snapshot(source_db, dest_db, include_devices)` opens `source_db` and runs `VACUUM INTO ?1` to produce a transactionally consistent, single-file SQLite snapshot even while `hq daemon` is live in WAL mode.
- The exported copy resets non-inactive rows to `status = 'inactive', needs_reason = NULL` and clears `remote_devices` unless `include_devices` is true.
- `remap_cwds(db_path, remaps)` rewrites `sessions.cwd` where `cwd == old` or starts with `old/` inside a single transaction.

## D2. Archive layout & trust boundaries (`crates/hq-cli/src/backup.rs`)
- Allow-listed archive entries: `manifest.json`, `state.db`, `config.toml`, `remote.key` (only when `--include-keys`), and `themes/<name>.toml`.
- `manifest.json` records `schema_version = 1`, Headquarter version, `includes_keys`, and per-file SHA-256 digests.
- Import validates member names via `tar -tzf` before extraction, verifies every SHA-256 digest in a private `0700` staging folder, blocks if `agentd.sock` responds (unless `--dry-run`), and applies `--remap` before writing to `HQ_DATA_DIR` / `HQ_CONFIG_DIR`.

## D3. `hq doctor`
- Read-only diagnostic printing daemon state, data/config paths, SQLite quick_check + counts, login-shell PATH availability, and discovered agent paths/versions/`--help` flag contracts.
