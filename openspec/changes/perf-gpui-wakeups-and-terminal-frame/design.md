# Design

Approved by owner on 2026-12-04 (Phase 1B of the roadmap plan).

## 1. macOS display link idle cutoff
`IDLE_DISPLAY_LINK_STOP` in `vendor/gpui-pre-macos/src/window.rs` drops from `1 s` to `80 ms` (~5 frames at 60 Hz, ~9 frames at 120 Hz): still long enough to bridge typing and streaming bursts without restart stalls, while cutting idle trailing ticks by >12x.

## 2. Visibility-aware workspace timers and single-pass settings reload
- `Workspace` tracks `window_visible: bool` from `observe_window_visibility`.
- While `!window_visible`, `motion`, `clock`, and `reload` tasks are dropped (zero periodic wakeups for hidden/minimized windows). Restoring visibility immediately runs `reload_settings`, restarts the reload and age-rollover timers, and calls `cx.notify()`.
- `next_age_rollover(sessions, now_ms, usage_visible)` computes the exact delay until the next sidebar relative-age bucket flips (`0m`->`1m`, `59m`->`1h`, `23h`->`1d`, `6d`->`1w`), clamped to `[1 s, 60 min]` (or `60 s` max when usage details are open).
- `settings::read_all` reads `SettingsWatcher::current()` once and only queries macOS CoreText `has_face` when `font` settings actually changed.

## 3. Zero-alloc cell joining, O(1) IME cursor, row-level ShapedLine cache, and batched output
- `frame::text_runs` checks `joins` before allocating, pushing `cell.ch` and `cell.zerowidth` directly onto the current run's `String`.
- `frame::cursor(model)` extracts only the visible cursor position in O(1) without allocating a `Frame` or running WCAG contrast math, used by `TerminalView::bounds_for_range`.
- `TerminalView` holds a `PaintCache` (`Rc<RefCell<PaintCache>>`) caching `Metrics` and per-row `ShapedLine` runs keyed by `(scale_factor, font config, row content + style + cursor-override dual-hash signature)`. Only dirty rows invoke `text_system().shape_line(...)`.
- `TerminalSession` drains up to 64 queued channel events / 256 KiB per wakeup via `rx.try_next()` and triggers a single `cx.notify()` per batch.
