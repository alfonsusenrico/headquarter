# Tasks

- [x] Harden `crates/hq-store/src/backup.rs` (`busy_timeout`, `DELETE` journal mode, `table_exists`, `clear_remote_devices`).
- [x] Harden `crates/hq-cli/src/backup.rs` and `crates/hq-cli/src/agents.rs` (archive type + symlink + un-manifested checks, lock, `--force`, atomic DB replace, `0o700`/`0o600`, `themes/`, `hq doctor`).
- [x] Fix `QrColor::detect` in `crates/hq-cli/src/remote.rs` and add unit tests.
- [x] Update `.github/workflows/windows.yml`, `scripts/provider-watch`, and `AGENTS.md`.
- [x] Add regression tests in `crates/hq-cli/tests/backup.rs`.
- [x] Run fmt, clippy, unit + integration tests, `provider-watch --self-test`, and `openspec validate --all --strict`.
