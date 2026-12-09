# Design: Fixed resting PTY height with local IME viewport panning

## D1. Measure resting PTY height outside `imePadding()`

In `SessionScreen.kt`, move `Modifier.imePadding()` inside an outer `BoxWithConstraints(Modifier.weight(1f))` whose `bodyHeightPx` stays constant across keyboard animations. Measure the bottom key-bar column height via `onSizeChanged` when `!imeActive` (`!WindowInsets.isImeVisible && WindowInsets.ime.getBottom(density) == 0`).

- While `!imeActive`, pass `fullHeightPx = null` so `TerminalView` sizes the PTY grid from its own `constraints.maxHeight` (which equals `bodyHeightPx - restingKeyBarHeightPx` to the exact pixel).
- While `imeActive`, pass `restingTerminalHeightPx(bodyHeightPx, ..., restingKeyBarHeightPx, ...)` so `fullCols` and `fullRows` remain constant across every frame of keyboard open, typing, and keyboard close.
- **Rejected alternative:** debouncing `phone.resize` until `!WindowInsets.isImeAnimating`. Live PTY testing on `agy 1.5.27` proved `agy` still clears (`\x1b[2J`) and repaints even on a single rows-only resize, causing two jarring full repaints on every keyboard open/close cycle.

## D2. Local viewport panning and coordinate mapping in `TerminalView`

When the visible canvas height above the keyboard is shorter than the resting PTY grid (`maxScrollPx > 0`), `TerminalView` computes a pixel pan offset (`terminalViewport`) clipped via `Modifier.clipToBounds()`:

- Anchor `idealScrollPx` to keep `lastOccupiedRow(lines)` visible at the bottom above `FoldedKeys` (handling both normal-screen `agy`/`codex`/shells and hidden-cursor full-screen prompt boxes like Claude Code).
- When `cursorVisible` is true, keep `cursorRow` inside the visible band so top-of-screen editors (such as `vim`) stay focused on the active line.
- Allow vertical drags to pan `localScrollBack` smoothly across hidden upper rows before forwarding overflow lines to `phone.scroll(...)`, and unwind `coreScrolledBack` before panning back down (`splitScrollDelta`).
- Map taps, long presses, and scroll centroids back to full grid rows via `screenRowAt` using the live `scrollPx` offset, and reset `localScrollBack` to `0` on typing, key-bar taps, `Live` button press, or keyboard dismissal.

## D3. Debounce post-open resizes (pinch and orientation)

Report the initial `(cols, rows)` immediately when opening a session so attach has zero added delay, then debounce subsequent `(cols, rows)` changes by `150 ms` (`RESIZE_SETTLE_MS`) in `LaunchedEffect(resetKey, cols, rows)` so pinch-to-zoom sends a single `Request::Resize` after settling.

## Failure and compatibility behaviour

No protocol or daemon changes; fully compatible with `v0.7.0` hosts and older hosts speaking protocol 18. If a session screen opens while the IME is already shown (before `restingKeyBarHeightPx` is observed), `restingTerminalHeightPx` adds one key row (`48.dp + KeyGap`) to estimate the resting `KeyGrid` height and snaps cleanly once the IME closes.
