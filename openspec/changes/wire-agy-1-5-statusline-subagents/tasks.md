# Tasks

- [x] Empirically probe `agy 1.5.26 --settings` `statusLine` and `agy usage --json` in isolation and save sanitized evidence in `research/evidence/agy-1-5-statusline/schema.md`.
- [x] Wire per-session `--settings` `statusLine` and read-only owner statusLine discovery in `crates/hq-signals/src/adapters/agy.rs`, `mod.rs`, and `provider.rs`.
- [x] Add `AgyStatusReport`, `parse_agy_status_line_quota`, `agy usage --json` with fallback, `WorkTracker::set_agy_work`, and `--agent` on `hook-statusline`.
- [x] Handle `AGY_STATUS_KIND` on the daemon (`host/mod.rs`, `host/details.rs`, `host/usage.rs`, `session.rs`) and update `docs/provider-contracts.json`.
- [x] Run formatting, clippy, unit and integration tests, `provider-watch --self-test`, and `openspec validate --all --strict`.
