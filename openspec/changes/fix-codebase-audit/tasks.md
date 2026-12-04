# Tasks

## 1. Daemon, signals, config, and probe fixes

- [x] 1.1 Fix `hq-daemon` remote connection displacement, `remote_pair`/`follow_phones` race, `Hosted::output`/`detach` handoff, `resume`/`shell_for` reservation + `Arc::ptr_eq`, post-spawn reaping, `usage` TOCTOU & `self.paths.dir`, `DetailsBook` eviction, `agent_check` serialization, and `remove.rs` id check + env stripping. Evidence: unit and host tests in `hq-daemon` and `hq-cli`.
- [x] 1.2 Fix `hq-signals` (`PostToolUseFailure` hook, `HistoryReader` eviction, `claude_transcript` id check, UTF-8 safe `parse_utc_timestamp`/`pool_name`, checked `codex_server` length, capped `CodexRollout` partial, `PARENT_SESSION_MARKERS`), `hq-config` (`setup::edit` home, `selection_text`, theme path/header safety), and `hq-probe` (`--socket`). Evidence: unit tests in `hq-signals`, `hq-config`, `hq-probe`.

Expected Result: daemon, signals, config, and probe pass tests with zero resource/lifecycle races.

## 2. Remote, client, and protocol fixes

- [x] 2.1 Fix `hq-remote` (`Reader`/`Writer` immediate cancel on `finish()`, `open_bi`/`write_frame` timeouts, `Link::close` generation fence, single-alloc `read_frame` with clean-vs-truncated EOF, `examples/phone.rs`), `hq-client` (atomic `write_frame`, immediate `ProtocolMismatch` bail), and `hq-protocol` (truncated header EOF). Evidence: unit tests in `hq-remote`, `hq-client`, `hq-protocol`.

Expected Result: remote streams close immediately without leaked threads and frames never interleave.

## 3. Desktop app fixes

- [x] 3.1 Fix `hq-app` (`OpenSessions` local `Path::is_dir` only for `HostId::Local`, non-blocking `TerminalSession::send` + cursor preservation, multi-host `pending_shown` / `start_failures_told` / update `local_sessions()` / `NewSession` host filter, `update.rs` `data_dir` staging & curl flags, light-mode `apply_seeds`, bare-binary macOS notice, `open_notified` modal dismissal, `zip_entry` limit, `Beside::Review` suppression). Evidence: unit tests in `hq-app`.

Expected Result: Windows/cross-OS Add sessions works and desktop UI never blocks on stalled remote streams.

## 4. Mobile core and Android fixes

- [x] 4.1 Fix `hq-mobile` (`link.rs` timeouts + teardown + `link_id` fence + `reopen` `NotLive`, `pair`/`unpair` reconnect, `send_image` active-session guard, wide-char `Span` + `zerowidth`, `Input` chunking, `Drop for Phone`, off-lock `computers.save`, `ScrollBatch::add` saturating add, NaN-safe `used_percent`). Evidence: unit tests in `hq-mobile`.
- [x] 4.2 Fix `mobile/android` (`PairScreen` CameraX unbind & guards, `SessionScreen` retry & serialized terminal ops, `PhoneKey` crash recovery & `fsync`, `Core`/`UpdateCheck`/`HomeScreen` JSONException/pre-release/lock/startActivity/ComputersSheet, `TerminalView` RGB contrast & UTF-16 column alignment, `SendImage` memory bounds, `MainActivity` nav stack across lock, Main-thread Compose mutations, `Common.kt` agent fallback, `data_extraction_rules.xml` `path="."`). Evidence: `./scripts/android-core`, ktlint, Android Lint, Kotlin unit tests, APK builds.

Expected Result: Android leaks no camera or link resources, survives key/network errors, and preserves contrast and wide-char alignment.

## 5. Scripts, CI, packaging, and verification

- [x] 5.1 Harden `scripts/check`, `scripts/install.sh`, `scripts/agent-check`, `.github/workflows/{build-android,windows,build-windows-installer}.yml`, `packaging/windows/headquarter.iss`, `deny.toml`, and `crates/hq-cli/Cargo.toml`. Evidence: `sh scripts/test-install.sh`, `cargo deny --locked check`, and full `./scripts/check`.
- [x] 5.2 Run full `./scripts/check` and record results in `verification.md`; keep branch local until owner accepts.

Expected Result: all Rust, Android, installer, dependency, and OpenSpec checks pass locally.
