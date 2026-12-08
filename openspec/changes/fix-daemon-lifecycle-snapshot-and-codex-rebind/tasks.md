# Tasks

- [x] Fix B1 (`session.rs` `apply_hook`/`report_from`, `claude.rs` `Interrupt` hook) + unit tests.
- [x] Fix M1 (`remote.rs` `Request::Resume { cwd: Some(_) }` desktop-only) + unit test.
- [x] Fix M7 (`external.rs` `RolloutMetaCache`, async `schedule_codex_conversation_refresh`, live + external ownership checks) + unit test.
- [x] Fix M8 + minor 8 (`session.rs` resize lock order, `snapshot.rs` leading blank / scrollback / WRAPLINE, `modes.rs` alt-screen exit) + unit tests.
- [x] Fix M9 (`claude_usage.rs` `Disconnected`, process-group `hangup_group`/`force_kill_group`).
- [x] Fix M10 + M11 + minors 5/7/9/10 (`resume` post-spawn `update_cwd`, CLI `--cwd` absolutize, `folder_cache` + `probe_unique_folders`, `login_path_settled` Condvar, `WorkTracker::pending` clear, `filter_extra_args`, `agent.capabilities()` + element-wise `removal_ways`).
- [x] Run fmt, clippy, unit tests, daemon integration tests (`catchup`, `protocol18`, `host`), and `openspec validate --all --strict`.
