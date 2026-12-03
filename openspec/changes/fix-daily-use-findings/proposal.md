# Fix the owner's daily-use findings: Windows keys and drag, status, reconnect display

Status: approved by the owner on 2026-12-02 as the first change.

## Why

From daily use (owner, 2026-11-30); audit in `research/notes/2026-11-30-owner-findings-audit.md`:

- Windows: Ctrl+Shift+1, Ctrl+Shift+2 and Ctrl+Shift+/ do nothing. gpui-pre-windows clears Shift
  for digit and punctuation keys (`keyboard.rs` `get_keystroke_key`), so `is_command` never
  matches. The shell toggle (Ctrl+Shift+T) has no visible way in off macOS.
- Windows: the window cannot be dragged from the agent pane's header, only from the strip above
  the sidebar (`workspace/header.rs:208` has no drag area; `fix-windows-app` D3).
- Status: a hosted session sometimes shows no status while working, and sometimes "working"
  while idle waiting on background jobs. The only blank state is "elsewhere", set from the
  outside scan on any row with no check that the session runs here (`host/mod.rs:838`,
  `sidebar/model.rs:29`). The host log records no status changes, so causes cannot be
  confirmed afterwards.
- After the internet dropped, the terminal pane looked garbled. Cause not established: the
  host's raw 1 MiB replay redrawn at another width (H1) or the frozen pane before reconnect
  (H2).

## Expected Outcome

- On Windows every shortcut in the Keyboard Shortcuts window works as listed.
- On Windows the window moves by dragging the agent pane's header; its links, meter and window
  buttons still work.
- A session running in Headquarter always shows its own status, never the blank "elsewhere".
- The host log lets the owner and agents see why a status changed.
- The reconnect display fault is reproduced, explained, and fixed (or ruled out with evidence).

## What Changes

- D1 Windows shortcuts: match shifted digits and punctuation without Shift on Windows.
- D2 Windows drag: the pane header is a drag area; clickable parts occlude it.
- D3 Elsewhere guard: a hosted, running session is never marked elsewhere; outside processes of
  its conversation are not linked to it.
- D4 Status log lines: ids and states only.
- D5 Reconnect display: experiment first, then the fix the evidence supports.

## Non-goals

- A menu bar on Windows or Linux.
- Changing Claude Code's daemon or its config.
- Content in logs (titles, input, output).
- The phone scroll latency work (`fix-phone-scroll-latency`, separate branch).

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `desktop-app`: Windows shortcuts and header drag.
- `external-sessions`: hosted running sessions are never linked as elsewhere.
- `agent-status`: status changes are logged.
- `terminal-pane`: reattach after a lost link shows a correct screen (after D5's experiment).

## Impact

`crates/hq-app` (`shortcuts.rs`, `workspace/header.rs`, `workspace/caption.rs`, terminal
reattach), `crates/hq-daemon` (`host/outside.rs`, `host/mod.rs`, `session.rs` replay),
`crates/hq-signals` (status tracker log hook). No protocol change expected; if D5 needs one,
it is surfaced to the owner first. Release as 0.4.x on the owner's go.

## Release prerequisites approved 2026-12-03

The owner requested the next installable patch and approved replacing the five direct
chrono dependencies, updating url and curve25519-dalek to patched versions and stabilizing
the pairing integration test. Preserve local civil dates and daylight-saving behavior,
time displays, wire timestamps, expiry, code single use, guess limits and withdrawal.
Verify with the existing date and pairing suites, targeted timezone regressions,
cargo-deny and the full project check before submitting for merge.
