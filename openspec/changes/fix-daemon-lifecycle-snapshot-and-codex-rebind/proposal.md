# Fix daemon session lifecycle, VT snapshots, Codex rebind, and remote resume boundary

Status: approved by the owner on 2026-12-08 (`research/notes/2026-12-08-v060-post-soak-audit.md`, PR 1).

## Why

Post-v0.6.0 soak logs and audit surfaced critical daemon reliability and security defects:
1. Live Claude Code sessions could become permanently stuck in `Status::Inactive` after in-process transitions (`/clear`, `/compact`, `/resume`, `/restart`) fired `hook:SessionEnd` while the PTY remained alive, and `Hosted::report_from` rejected `resume`/`fork` sources.
2. `host/remote.rs::allowed()` allowed paired phones to send `Request::Resume { cwd: Some(...) }`, mutating a session's folder path remotely.
3. `Host::refresh_codex_conversation` ran synchronous 512 KiB rollout tail reads on `pump_output`, missed `NeedsYou -> DoneUnread`, and only checked SQLite's first matching row instead of all live and external Codex sessions.
4. Host VT snapshot resize raced `master.resize` ahead of `buffer.term.resize`, omitted leading blank viewport rows, misaligned viewports with scrollback + trailing blank rows, broke cursor rows after `WRAPLINE` into blank continuation rows, and left `Modes::alternate_screen()` stuck across mismatched `47`/`1047`/`1049` exit codes.
5. Hidden Claude `/usage` probes spun for 12 s on early PTY exit (`RecvTimeoutError::Disconnected`), and child reaping signaled only the wrapper PID instead of the PTY process group.
6. `Host::resume` mutated `store.update_cwd` before spawn/conflict checks, `hq` forwarded relative `--cwd` against the daemon CWD, synchronous `Path::is_dir()` ran on startup and hot broadcasts, one-shot `usage(false)`/`refresh_usage()`/`claude_turn_ended_elsewhere` did not wait for `login_path_settled`, `WorkTracker::pending` could leak across turns, reserved flags in `extra_args` were unguarded, and `agent.capabilities()` was not wired into runtime checks.

## What Changes

- Ignore `EventKind::Ended` in `Hosted::apply_hook` (only `Host::on_exit` ends hosted PTYs), adopt `resume`/`fork` in `Hosted::report_from`, and register Claude's `Interrupt` hook.
- Restrict `Request::Resume { cwd: Some(_) }` to desktop clients in `host/remote.rs::allowed()`.
- Add metadata-only `RolloutMetaCache`, run Codex rebinding asynchronously off `pump_output` on `DoneUnread` or turn completion, and guard against live and external Codex ownership.
- Fix VT snapshot resize lock order (`redraw -> buffer -> master` + `repainted.notify_all()`), blank/scrollback/WRAPLINE snapshot serialization, and unified alt-screen exit clearing.
- Handle `Disconnected` immediately in `claude_usage.rs`, signal PTY process groups (`kill_process_group`) in `reap_child`, defer `update_cwd` until post-spawn, absolutize CLI `--cwd`, cache/deduplicate `folder_exists`, wait on `login_path_settled` (`Condvar`), clear `WorkTracker::pending` on turn end/interrupt/clear, filter reserved `extra_args`, and consume `agent.capabilities()` at runtime + element-wise `removal_ways`.

## Non-goals

- Protocol changes (stays on Protocol 18).

## Capabilities

No new capabilities added (`database`, `deployed` unchanged).
