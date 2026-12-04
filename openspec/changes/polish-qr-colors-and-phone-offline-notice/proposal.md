# Polish pairing QR contrast and Android offline notice timing

Status: approved by the owner on 2026-12-04 (`research/notes/2026-12-04-roadmap-plan.md`, Phase 0, D0.1 = 45 s).

## Why

1. `hq remote pair` paints its terminal QR code with ANSI 16-color `\x1b[30;107m`, which themes remap (for example slate gray on muted gray in Catppuccin Latte), hurting phone camera scanning.
2. On Android, `CANT_REACH_MS` waits 120 seconds before switching the banner from "Reconnecting" to "<computer> is offline", and the computer row stays on "reconnecting…" even after the timeout.

## What Changes

- Upgrade `hq remote pair` QR rendering in `crates/hq-cli/src/remote.rs` to use 24-bit truecolor black-on-white (`38;2;0;0;0;48;2;255;255;255`) when `COLORTERM` advertises truecolor/24bit, 256-color RGB-cube black-on-white (`38;5;16;48;5;231`) on 256-color terminals, ANSI-16 fallback otherwise, and plain output when piped or `NO_COLOR` is set.
- Lower `CANT_REACH_MS` in `HomeScreen.kt` from 120 seconds to 45 seconds (D0.1), trigger a single timer recomposition at the 45-second mark while reconnecting, and update `ComputerRow` wording from `"reconnecting…"` to `"offline"` once the threshold passes.

## Non-goals

- Protocol changes (stays on Protocol 17).
- Changes to iroh dial intervals or retry backoff.

## Capabilities

No new capabilities added (`database`, `deployed` unchanged).
