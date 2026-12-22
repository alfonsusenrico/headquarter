# Add an office view

Status: approved by the owner on 2026-12-22.

## Why

The sidebar tells the owner what each session is doing, but as a list. The owner asked, for fun,
to see Headquarter as a real headquarters: a small pixel-art office where every session is a
person, every group is a room, and what people do shows what the agents are doing right now.

## Expected Outcome

The owner presses ⌘3 or the office button and the terminal pane becomes a living office. Working
agents type at their desks, agents that need the owner queue in "Your office", idle ones relax and
chat, and inactive ones have gone home. Clicking a person opens that session's terminal.

## What Changes

- A new office view in the desktop app that takes the place of the terminal pane. The sidebar stays.
- It opens and closes with ⌘3 (Ctrl+Shift+3 on Linux and Windows), a button beside the sidebar's
  search field and in the icon rail, and Window ▸ Office on macOS.
- It shows the sidebar's sessions and groups live, from every connected host.
- Pointing at a person shows a small card. Clicking one, or choosing one with the arrow keys and
  Enter, opens the session.
- Its own motion rule: at most 12 frames a second, only while the office is on screen.
- Our own artwork, drawn in code, with a dark and a light palette.

The look and layout are the preview the owner accepted on 2026-12-22
(`research/prototypes/office-view/`).

## New since the preview

The preview's sample sessions did not cover these real cases. The design proposes how each looks
(design D4), and the owner reviews them in the running app (task 4.1):

- a session running in another terminal, one starting, and one on a computer that cannot be reached
- a session open on a phone, and an agy plan waiting for review

## Non-goals

- The phone app, a separate office window, and opening on the office at start.
- Settings, custom characters or furniture, sound, and moving sessions by dragging people.
- Acting on a session from the office (answering, closing, renaming, resuming). It only opens them.
- Any change to the host, the protocol, the database, or the agents' integration.
- A release. That is a separate decision.

## Capabilities

- New spec: `office-view`. No existing requirement changes. `session-sidebar`'s "Motion within a
  frame budget" keeps governing the sidebar only.
- No project capability is added (`database`, `deployed` unchanged), so no new standards apply.

## Impact

- Code: `crates/hq-app` only: a new `office/` module, and small changes to `workspace.rs`,
  `shortcuts.rs` and `menus.rs`.
- No new dependency, no network use, and nothing new stored or logged.
- Agent CLIs: none involved. The view reads statuses the app already has.
- Cost, from the GPUI trial on an Apple M4 (`research/notes/2026-12-22-office-view.md`): about 3% of
  one core while the office is open. Name labels and the live sidebar were not in that figure.
