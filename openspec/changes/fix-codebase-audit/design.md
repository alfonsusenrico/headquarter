# Design: codebase audit bug and resource-leak fixes

## Context

Every defect fixed here is documented with `file:line` evidence in `research/notes/2026-12-04-codebase-audit.md`. None changes protocol 16 or SQLite schema.

## Decisions

1. **Resource-first concurrency fixes in `hq-daemon` & `hq-signals`**: Close displaced QUIC connections on insert; prevent orphaned PTYs/shells via atomic reservation sets + `Arc::ptr_eq`; never prune viewers inside `output()`; evict deleted files from `HistoryReader::files`, unfollowed inactive entries from `DetailsBook`, and failed tool calls via `PostToolUseFailure`; cap `CodexRollout` partial lines. Rejected: adding background GC sweeps (evicting on existing hooks/scans costs zero extra wakeups).
2. **Non-blocking remote transport in `hq-remote`, `hq-client`, `hq-app`**: Signal `Reader::read()` immediately from `Writer::finish()` via `Arc<tokio::sync::Notify>` + `recv.stop(...)`; push desktop `TerminalSession::send` through a bounded per-stream background writer channel (`sync_channel(256)`) so a stalled QUIC stream never freezes GPUI; serialize `Writer::write_frame` atomically under one mutex lock. Rejected: unbounded writer channels (would grow RAM under stalled links).
3. **Per-host accuracy in `hq-app`**: Gate `OpenSessions` local `Path::is_dir` to `HostId::Local`; filter `NewSession` sessions by target host; hold `pending_shown` until found or all hosts finish; key `start_failures_told` by `HostId`; check `local_sessions()` only during app updates; stage `install.sh` inside `0700` `data_dir` with `curl` timeouts and `--proto =https`.
4. **Mobile core and Android lifecycle/privacy/contrast hardening**: Fence `hq-mobile::Shared` with monotonic `link_id`, bound all dial/handshake/upload awaits with `ANSWER_WAIT`, close `Endpoint` cleanly on all exit paths, and stop merging narrow cells into wide `Span`s. In Android, unbind CameraX in `PairScreen` `onDispose` (major camera/battery fix), serialize terminal open/close/resize on a single-threaded dispatcher, reset `opened = false` on open failure, harden `PhoneKey` + `UpdateCheck` against crashes, port desktop `readable(fg, bg)` WCAG contrast to `TerminalView.kt`, bound `SendImage` decoding, and add explicit `path="."` in `data_extraction_rules.xml`.
5. **Fail-closed scripts, installer safety, and CI/license hygiene**: Fail closed on missing `cargo-deny`/`openspec` in `scripts/check`; eliminate `eval` and preserve `$SIGNING_KEYCHAIN` in `scripts/install.sh`; harden GitHub workflows (`{ yes || true; }`, `persist-credentials: false`, `env:` vars, `--locked`, `--no-default-features`) and bundle `LICENSE-MIT`, `LICENSE-APACHE`, and `NOTICE.md` in `headquarter.iss`.

## Failure behaviour and rollback

No wire protocol or database schema changes. Every fix is isolated, backward-compatible with v0.4.3 peers, and reversible via revert commit.
