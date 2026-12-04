# Proposal: GPUI idle wakeups and terminal frame performance

## Why

Idle and streaming desktop CPU/battery usage had five concrete hot spots:
1. `vendor/gpui-pre-macos` kept `CVDisplayLink` ticking for a full `1 s` after every single frame demand, causing 60-120 unnecessary display-link wakeups after every tiny update.
2. `Workspace` kept its 30 s relative-age clock, 1 s settings poll (calling `watcher.current()` 3 times and CoreText font lookup every second), and sidebar animation timer running even when the window was hidden or occluded.
3. `frame::text_runs` allocated a fresh heap `String` for every single visible terminal cell (~4,800 allocations per frame on a 120×40 grid).
4. `TerminalView` re-shaped every terminal row through GPUI's text system on every frame, re-measured font metrics on every frame, and ran full `frame::build` just to answer IME `bounds_for_range`.
5. `TerminalSession` woke GPUI and called `cx.notify()` once per individual PTY output frame under burst output instead of draining queued chunks in a batch.

## What changes

- Lower `IDLE_DISPLAY_LINK_STOP` in `vendor/gpui-pre-macos/src/window.rs` from `1 s` to `80 ms` and update `README-HEADQUARTER.md`.
- Pause `Workspace` motion, settings reload, and relative-age timers while the window is hidden, schedule age updates on exact next bucket rollovers, and collapse `reload_settings` to one `SettingsWatcher::current()` call without repeated CoreText checks when fonts are unchanged.
- Eliminate per-cell `String` allocations in `frame::text_runs`, add O(1) `frame::cursor()` for IME `bounds_for_range`, cache font `Metrics` and per-row `ShapedLine` runs in `TerminalView`, and batch queued PTY chunks in `TerminalSession`.
