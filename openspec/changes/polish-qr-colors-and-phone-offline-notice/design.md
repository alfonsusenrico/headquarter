# Design

## D1. Theme-proof terminal QR contrast (`hq remote pair`)
- `QrColor::detect(is_tty, no_color, colorterm, term)` chooses:
  - `Plain` when stdout is not a TTY or `NO_COLOR` is set.
  - `TrueColor` (`\x1b[38;2;0;0;0;48;2;255;255;255m`) when `COLORTERM` contains `truecolor` or `24bit`.
  - `Color256` (`\x1b[38;5;16;48;5;231m`) when `TERM` advertises 256 colors or a modern terminal emulator (`256color`, `kitty`, `ghostty`, `wezterm`, `alacritty`).
  - `Ansi16` (`\x1b[30;107m`) as a conservative fallback for basic terminals.

## D2. 45-second Android offline notice and consistent row state (D0.1)
- `CANT_REACH_MS` drops from `120_000L` to `45_000L`, long enough to cover one initial dial plus relay fallback without false offline flashes on mobile handoffs.
- While `status is LinkStatus.Reconnecting`, `HomeScreen` schedules one `LaunchedEffect` delay until `status.sinceMs + CANT_REACH_MS` so both `ConnectionBanner` and `ComputerRow` flip to offline right on time without continuous polling.
- `linkWord(status, offline)` returns `"offline"` when `status is LinkStatus.Reconnecting && offline`, and `Dot` stops breathing once offline.
