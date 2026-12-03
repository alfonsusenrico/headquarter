# Design: daily-use findings

## Context

Audit: `research/notes/2026-11-30-owner-findings-audit.md` (file:line evidence). Owner reported
the findings on 2026-11-30 from the Mac app, the Windows app (a client of the Mac host) and the
phone.

## Decisions

### D1. Shortcuts with shifted keys on Windows

gpui-pre-windows turns Ctrl+Shift+1 into key `!` with Shift cleared (also `@` for 2 and `?` for
`/`). `is_command` (`shortcuts.rs:38`) needs Shift off macOS, so these never match. On Windows,
match a shortcut whose table entry has a `shifted` alias when the key equals that alias and
Ctrl is held, Shift or not. A unit test feeds the Windows forms. The Keyboard Shortcuts window
keeps showing Ctrl+Shift+<key>.

Rejected: patching the vendored GPUI Windows crate (it is not vendored; a fork to maintain).

### D2. The pane header drags the window on Windows

The header container gets `window_control_area(WindowControlArea::Drag)` under `cfg!(windows)`.
GPUI checks control areas in insertion order, so every clickable part of the header (folder,
meter, left group, links) and each caption button calls `.occlude()` to block the drag hitbox
below it. Double-click maximizes (HTCAPTION). This reverses `fix-windows-app` D3's "the header
is not a drag area"; the clicks it protected stay working through occlusion.

Rejected: dragging only the empty middle (works, but a narrow target when the header is full).

### D3. A hosted running session is never "elsewhere"

`describe` sets `external` only for rows that have no live hosted process. The outside scan does
not link a process to a row whose session runs in this host (Claude Code's daemon copy
`bg-spare`, and `claude agents --json` entries without a pid). Hooks carrying this session's
`HQ_SESSION` from a process that is not the hosted agent or its descendants are counted as
"another conversation" (the existing gate) instead of the session's own. Phase 1 first confirms
with a process listing that a daemon copy exists while the row is blank.

### D4. Status changes in the host log

One line per change: `status session=<id> from=<state> to=<state> source=<osc|hook:<name>|output>`,
and `outside link session=<id> pid=<pid> kind=<kind>` / `outside unlink session=<id>`. Ids and
states only, no titles or content (project rule). Rate: only on change.

### D5. Reconnect display: experiment, then fix

Sandbox host (`HQ_DATA_DIR`, `HQ_CONFIG_DIR`), paired app over a relay, inline Claude with long
history, stand-in phone attached once at a narrow width:
A switch away and back (no network change); B block the link > 40 s; C block < 20 s. Garbling
in A confirms H1 (replay at other widths). A frozen pane with ignored keys in B confirms H2.
Fix by evidence; candidates: H1, replay only from the last full-screen clear or the agent's own
repaint at the current width; H2, the pane reattaches itself when the stream ends and shows
"Reconnecting" instead of dropping keys silently. The chosen fix and its spec are written into
this design before building.

On 2026-12-02 the isolated desktop reached a real paired host through a relay. An inline
stand-in emitted 500 synthetic history lines, attached at 38 columns, and repainted at the
desktop width. Pausing only the test host for 12 s, then for 55 s, isolated transport loss.
The long loss left the last frame visible, an error at the foot of the pane, and a reconnect
notice in the sidebar. Restoring the host restored the screen. In the pane, a failed reader
clears the writer and terminates, and input silently returns with no writer. A terminal
stream lost independently of the sidebar has no recovery trigger.

Chosen correction: after a remote agent stream breaks, show reconnecting and retry the
attachment at the current dimensions. Discard offline input with visible feedback. Start a
fresh terminal model before consuming catch-up on the new stream. A host refusal or agent
exit ends the attempt. Leave inline replay intact: the stand-in's width experiment did
not establish the reported Claude history corruption. No wire change.

The December 3 outage experiment showed two desktop connections opening 31 ms apart after recovery. The second displaced the first. Serialize reconnection on each paired host link so the terminal and sidebar share one new connection. Only the failed connection may be discarded when opening its stream fails.

## Failure behaviour

D1 to D4 change no protocol or data. D3 errs toward showing the hosted status. D4 lines are
small and only on change.

## Risks

- D2: a missed `.occlude()` makes a button drag the window; the check clicks each part.
- D3: a real second copy of the conversation opened by the owner outside Headquarter would no
  longer show as elsewhere while the hosted one runs; acceptable, the hosted one is live.

## Open questions

On 2026-12-03 the owner identified the original incident as the Mac desktop showing a session hosted on the same Mac. The local Unix socket and the agent’s upstream network connection are independent. The paired-client recovery result cannot establish the cause of this incident.
