# Replace raw 1 MiB catch-up byte ring with host-side VT snapshot

Status: approved by the owner on 2026-12-04 (`research/notes/2026-12-04-roadmap-plan.md`, Phase 1, D1.1 = 1,500-line scrollback).

## Why

Inline TUI agents such as `agy` scramble mid-replay when desktop or Android attaches over a relay:
1. Slicing `CATCH_UP_BYTES = 1 MiB` arbitrarily cuts mid-UTF-8/CSI/SGR sequences and drops active SGR/cursor/scroll state.
2. Storing raw output retains hundreds of superseded multi-width spinner frames (~1 MiB, taking ~20 s over a 45 KB/s relay).
3. Historical DSR/DA queries inside replayed bytes cause clients to echo phantom cursor reports (`^[[24;1R`) into live agent stdin.
4. `note_repaint()` only checks `\x1b[2J`, so inline agents wait the full 500 ms `REDRAW_WAIT` and receive double `SIGWINCH`.

## What Changes

- Maintain an in-memory host-side `alacritty_terminal::Term` (1,500-line scrollback per D1.1, never persisted to disk) inside each `Hosted` session (`crates/hq-daemon/src/snapshot.rs`, `session.rs`).
- Serialize a compact, wrapline-preserving VT snapshot on attach (~5–35 KB instead of 1 MiB, Protocol 17 compatible for desktop, phone, and `hq attach`) while keeping the alternate-screen modes-only optimization.
- Recognize inline display erases (`\x1b[2J`, `\x1b[J`, `\x1b[0J`) in `note_repaint()`, and stop forwarding DSR/DA replies during mobile setup `ask_now`.

## Non-goals

- Persisting terminal grids to disk or bumping Protocol 17.

## Capabilities

No new capabilities added (`database`, `deployed` unchanged).
