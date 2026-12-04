# Add pane header Shell toggle and Shortcuts button across desktop platforms

Status: approved by the owner on 2026-12-04 (`research/notes/2026-12-04-roadmap-plan.md`, Phase 2, D2.2 = all desktop platforms).

## Why

Windows and Linux have no top app menu bar, making the built-in shell panel (`Ctrl+Shift+T`) and keyboard shortcuts (`Ctrl+Shift+/`) hard to discover. Showing the same subtle controls across macOS, Linux, and Windows keeps the pane header consistent and surfaces the open/closed state of the shell panel at a glance.

## What Changes

- Add subtle `>_` (Shell panel toggle, active when open, shown for live hosted sessions) and `?` (Keyboard shortcuts) buttons at the right end of the session header in `crates/hq-app/src/workspace/header.rs`, left of Windows' 138 px caption reserve and occluded from window drag on Windows.
- Subtract the controls' fixed width when fitting `HeaderLine` so narrow panes drop secondary metadata cleanly without clipping.
- Add the Shell panel shortcut row to the first-run `Ready` card in `crates/hq-app/src/setup.rs`.

## Non-goals

- Protocol changes (stays on Protocol 17) or changing the shell panel's behavior.

## Capabilities

No new capabilities added (`database`, `deployed` unchanged).
