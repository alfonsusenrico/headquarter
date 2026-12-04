# Design

## D1. In-memory host `TerminalBuffer` (1,500-line scrollback)
- Each `Hosted` session keeps `TerminalBuffer` (`alacritty_terminal::Term<VoidListener>`, `scrolling_history = 1500`, initial size `80x24`, resized whenever the PTY resizes) alongside `Modes`.
- Terminal content remains strictly in memory and is never written to SQLite or logs.

## D2. Compact VT snapshot serializer (`crates/hq-daemon/src/snapshot.rs`)
- Alternate screen (`modes.alternate_screen()`): emits `modes.preamble()` only, matching `fix-phone-scroll-link D6`.
- Primary screen: emits oldest non-empty scrollback line through `max(last_non_empty_visible_row, cursor_line)`:
  - Emits SGR deltas only when foreground, background, or style flags change (named, 256-indexed, and 24-bit RGB).
  - Skips wide-char spacer cells and emits base chars with combining zero-width marks.
  - Preserves `Flags::WRAPLINE` by omitting `\r\n` on soft-wrapped rows so receiving clients at any width reflow naturally.
  - Positions the cursor relative to the last emitted line (`\x1b[nA\r\x1b[mC`), restores cursor SGR template, and appends `modes.preamble()`.
  - Never emits CSI query sequences (`\x1b[6n`, `\x1b[c`), eliminating phantom DSR/DA replies on attach.

## D3. Inline repaint detection & mobile setup guard
- `Hosted::note_repaint()` recognizes `\x1b[2J`, `\x1b[J`, and `\x1b[0J`.
- `hq-mobile`'s `Session::ask_now()` feeds any setup-time output locally without echoing terminal replies back before attach finishes.
