# Tasks

Status: approved by owner on 2026-12-04 (D1.1 = 1,500 lines).

- [x] 1.1 Implement `TerminalBuffer` and VT snapshot serializer in `crates/hq-daemon/src/snapshot.rs` with unit tests covering 1.2 MiB spinner compression, wrapline reflow across widths, wide CJK + truecolor SGR round-trip, cursor restoration, and alternate-screen preamble-only output.
- [x] 1.2 Wire `TerminalBuffer` into `Hosted` (`crates/hq-daemon/src/session.rs`), expand `note_repaint()` for inline erases, and guard mobile `ask_now()` against echoing setup replies (`crates/hq-mobile/src/link.rs`).
- [x] 1.3 Add end-to-end catch-up integration test in `crates/hq-cli/tests/catchup.rs` proving clean, compact replay and zero phantom stdin replies.
- [x] 1.4 Run workspace checks and strict OpenSpec validation, recording results in `verification.md`.
