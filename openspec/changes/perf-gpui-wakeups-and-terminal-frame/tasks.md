# Tasks

Status: approved by owner on 2026-12-04.

- [x] 1.1 Lower `IDLE_DISPLAY_LINK_STOP` to 80 ms in `vendor/gpui-pre-macos/src/window.rs` and update `README-HEADQUARTER.md`.
- [x] 1.2 Pause workspace motion/clock/reload timers while hidden, add exact `next_age_rollover` scheduling, and collapse `settings::read_all` to one watcher call with font-change-gated CoreText lookup.
- [x] 1.3 Eliminate per-cell `String` allocation in `frame::text_runs`, add O(1) `frame::cursor`, cache `Metrics` and per-row `ShapedLine` runs in `TerminalView`, and batch burst output in `TerminalSession`.
- [x] 1.4 Add focused unit tests and verify fmt, clippy, workspace tests, and strict OpenSpec validation.
