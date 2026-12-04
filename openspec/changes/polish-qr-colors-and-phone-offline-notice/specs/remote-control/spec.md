## ADDED Requirements

### Requirement: High-contrast terminal pairing QR
When `hq remote pair` draws a QR code to a colour-capable terminal without `NO_COLOR`, it SHALL paint pure black modules on a pure white background using 24-bit truecolor (`38;2;0;0;0;48;2;255;255;255`) or 256-color RGB-cube indices (`38;5;16;48;5;231`) so terminal colour themes cannot lower camera-scan contrast.

#### Scenario: Truecolor terminal
- **WHEN** the owner runs `hq remote pair` in a terminal with `COLORTERM=truecolor` and without `NO_COLOR`
- **THEN** each QR row is painted with `\x1b[38;2;0;0;0;48;2;255;255;255m` and reset with `\x1b[0m`

#### Scenario: 256-color terminal without COLORTERM
- **WHEN** the owner runs `hq remote pair` in a terminal with `TERM=xterm-256color`, no `COLORTERM`, and no `NO_COLOR`
- **THEN** each QR row is painted with `\x1b[38;5;16;48;5;231m` and reset with `\x1b[0m`
