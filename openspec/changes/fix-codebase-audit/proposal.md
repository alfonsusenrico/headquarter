# Fix codebase audit bugs, spec-compliance defects, and resource leaks

Status: approved by the owner on 2026-12-04 ("implement it all", keeping Headquarter resource-friendly).

## Why

A full codebase audit on 2026-12-04 (`research/notes/2026-12-04-codebase-audit.md`) verified concrete defects across the host daemon, remote transport, desktop app, Android app, and CI/install scripts—including a Windows/cross-OS blocker hiding remote past conversations, resource/connection/thread/camera leaks, startup crash paths on Android, and spec-compliance gaps.

## Expected Outcome

- Remote past conversations show properly in desktop "Add sessions" on Windows and cross-OS setups.
- Leaked QUIC connections, orphaned PTYs/shells, stalled remote reader threads, unbounded host memory caches, and active CameraX sessions after leaving `PairScreen` are eliminated.
- Desktop UI stays responsive when remote links stall, multi-host restore/notifications/updates/NewSession behave accurately per host, and light themes in Theme Creator and Android terminal output maintain readable contrast.
- Android pairing/unpairing/retry/key-recovery/update checks no longer wedge or crash.
- Local CI, installer, and GitHub release workflows fail closed and ship required licenses.

## What Changes

- **Daemon & signals (`hq-daemon`, `hq-signals`, `hq-config`, `hq-probe`)**: close displaced remote connections on insert; guard `remote_pair` across `RELAY_WAIT`; keep viewer removal exclusively in `detach()`; add atomic reservation guards to `resume`/`shell_for` + `Arc::ptr_eq` in `on_exit`; reap children on post-spawn failure; fix `usage` TOCTOU and `self.paths.dir` isolation; evict stale `HistoryReader`/`DetailsBook` entries; register/route `PostToolUseFailure`; cap `CodexRollout` partial buffer; validate `is_conversation_id` in `claude_transcript`; harden UTF-8 slicing and WebSocket bounds; pass `home` in `setup::edit`; accept `--socket` in `hq-probe hook-statusline`.
- **Remote & client (`hq-remote`, `hq-client`, `hq-protocol`)**: unblock remote `Reader::read()` on `Writer::shutdown()`; add handshake/stream timeouts and `Link::close()` generation fence; single-allocation `read_frame` with clean-vs-truncated EOF; atomic per-frame `Writer::write_frame`; immediate bail on `ProtocolMismatch` in `connect_or_start`.
- **Desktop (`hq-app`)**: apply local `Path::is_dir` only to `HostId::Local` in `OpenSessions`; offload remote `TerminalSession::send` off the UI thread and preserve cursor shape on reconnect; fix multi-host `pending_shown`, per-host `start_failures_told`, `local_sessions()` update busy check, `NewSession` host filtering, `update.rs` staging/curl flags, light-mode `apply_seeds`, bare-binary macOS notice, `open_notified` modal dismissal, `zip_entry` limit, and `Beside::Review` notification suppression.
- **Mobile & Android (`hq-mobile`, `mobile/android`)**: add link timeouts, single teardown tail, `link_id` fencing, `reopen()` `NotLive` handling, `pair`/`unpair` reconnect, `send_image` session guard, wide-char `Span` + `zerowidth` fix, `Input` chunking, `Drop for Phone`, off-lock `computers.save`; unbind CameraX on `PairScreen` dispose; fix `SessionScreen` retry and serialize terminal lifecycle; harden `PhoneKey` and `UpdateCheck`; add Android terminal RGB contrast clamping and UTF-16 safe column tracking; fix `SendImage` memory bounds, `MainActivity` lock-screen route preservation, `ComputersSheet` back/scroll, Main-thread Compose mutations, and `data_extraction_rules.xml` `path="."`.
- **Scripts, CI, packaging**: fail closed in `scripts/check`; remove `eval` and preserve keychain in `scripts/install.sh`; Linux tmp dir in `scripts/agent-check`; harden `build-android.yml`, `windows.yml`, `build-windows-installer.yml`, `headquarter.iss`, `deny.toml`, and `hq-cli/Cargo.toml`.

## Non-goals

- New product features from handoff section 7 or protocol version bumps (stays on protocol 16).
- Phone scroll pipelining (`fix/phone-scroll-latency`) and background phone notifications (`feat/phone-notifications`), handled on their own branches.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

None (`skip_specs: true`: all changes fix defects and resource leaks under existing specifications). No new project capability in `AGENTS.md`.

## Impact

Workspace crates (`hq-daemon`, `hq-signals`, `hq-config`, `hq-protocol`, `hq-remote`, `hq-client`, `hq-mobile`, `hq-app`, `hq-cli`, `hq-probe`), `mobile/android/`, `scripts/`, `.github/workflows/`, `packaging/windows/headquarter.iss`, `deny.toml`. Verified against existing agent integrations (Claude Code `2.1.334`, Codex, `agy`) with no agent config edits and protocol 16 unchanged.
