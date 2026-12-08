# Design: Harden backup import, doctor, QR color detection, and CI coverage

## Archive safety
- Pre-extraction: run `tar -tvzf` and require every entry's leading mode character to be `-` (regular file) or `d` (directory), blocking symlinks, hardlinks, FIFOs, and device nodes before extraction.
- Post-extraction: recursively inspect the staging directory with `symlink_metadata`, accepting only regular files and the single `themes` directory, and rejecting any regular file other than `manifest.json` that is not present in `manifest.files`.
- Database handling: gate `inspect_db`, `clear_remote_devices`, `remap_cwds`, and copy-to-destination on `manifest.files.contains_key("state.db")`. When restoring without `--include-keys`, explicitly clear `remote_devices` from the staged SQLite file.
- Concurrency and atomicity: hold a non-blocking exclusive lock on `paths.lock` during non-dry-run imports, check `--force` against every destination file that would be overwritten, and replace `state.db` via copy to `.state.db.import-<pid>.tmp` followed by `fs::rename` and WAL/SHM cleanup.

## Doctor, QR, and CI
- `hq doctor` captures login shell `PATH` into `hq_discovery::shell::remember_login_path`, checks `discovered.settings_error`, runs `<agent> --help` with a 5 s timeout and stripped parent markers, and checks token-boundary flags (`--conversation` added for `agy`).
- `QrColor::detect` checks `NO_COLOR` only when non-empty, returns `Plain` for `TERM=dumb` before consulting `COLORTERM`, and treats `*-direct` `TERM` values as `TrueColor`.
- `windows.yml` runs `cargo clippy --locked -p hq-discovery -p hq-signals --lib -- -D warnings` and `cargo test --locked -p hq-discovery update::` (avoiding Unix-only test harnesses).
