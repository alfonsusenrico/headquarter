# Proposal: Stop Android keyboard show/hide from re-rendering agent sessions

Approved by owner: 2026-12-09 ("do the recommended" — Option A: keep PTY height fixed at resting keyboard-closed height with local viewport panning above the IME, plus debounced pinch/orientation resizes).

## Why

Opening or closing the soft keyboard on Android caused `agy` sessions to actively clear and re-render repeatedly:

1. `SessionScreen` applied `Modifier.imePadding()` directly to the terminal column while `TerminalView` called `phone.resize(cols, rows)` immediately inside `LaunchedEffect(cols, rows)` on every frame of the Android 11+ IME slide animation (~10–20 intermediate `rows` values per open and close).
2. Live PTY measurements on `agy 1.5.27` confirmed `agy` emits a full `\x1b[2J` clear and repaint on every `rows`-only `SIGWINCH` (`10` clears / `5,850` bytes on a 10-step slide, and `1` clear even on a single rows-only resize with `cols` unchanged).

## Expected Outcome

- Showing or hiding the soft keyboard on Android sends zero `Request::Resize` / `SIGWINCH` events to the host PTY, so `agy`, Claude Code, Codex, and shells never re-render when the keyboard opens or closes.
- While the keyboard is open, `TerminalView` smoothly pans its local viewport over the resting full-height grid to keep the active prompt box and visible cursor directly above `FoldedKeys` + keyboard.
- Taps, long-press link copies, and vertical scroll drags map accurately through the local viewport pan offset (panning hidden local rows before forwarding to scrollback or agent mouse wheel, with typing/key taps snapping back to the live prompt).
- Pinch-to-zoom and rotation resizes debounce for 150 ms after settling so pinching sends one clean `Request::Resize` instead of a frame-by-frame flood.

## Non-goals

- Changing desktop resize behavior or daemon protocol (`hq-protocol` remains 18).
- Modifying `agy` or any agent CLI settings.

## Capabilities and standards

No new capability is added. Existing Android app standards apply (`ktlintCheck`, `lintDebug` with warnings as errors, JUnit unit tests, release R8 APK build, zero session content persisted or logged).

## Verified agent CLIs

- Antigravity `agy` 1.5.27 (measured live PTY `SIGWINCH` repaint behavior on rows-only single and animated resizes).
