# Tasks

Status: approved by owner on 2026-12-04 (D4.1 + D4.2).

- [x] 1.1 Implement `hq_store::backup` (`export_snapshot`, `remap_cwds`, `inspect_db`, `sha256_file`) with unit tests in `crates/hq-store/src/backup.rs`.
- [x] 1.2 Implement `hq backup export`, `hq backup import` (with `--remap`, `--include-keys`, `--dry-run`, `--force`, path-traversal guard, SHA-256 verification), and `hq doctor` in `crates/hq-cli/src/backup.rs` and `lib.rs`.
- [x] 1.3 Add end-to-end integration tests in `crates/hq-cli/tests/backup.rs` covering export/import round-trip, key exclusion by default, `--include-keys`, `--remap`, `--dry-run`, tampered archive rejection, and `hq doctor`.
- [x] 1.4 Run workspace clippy, tests, `cargo-deny`, and strict OpenSpec validation, recording results in `verification.md`.
