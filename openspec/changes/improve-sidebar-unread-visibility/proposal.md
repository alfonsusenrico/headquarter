# Surface unread replies in long desktop sidebars (Option A)

Status: approved by the owner on 2026-12-04 (`research/notes/2026-12-04-roadmap-plan.md`, Phase 2, D2.1 = Option A).

## Why

In a long sidebar with multiple groups, a finished session waiting to be read (`DoneUnread`) sorts in the same band as already-read sessions and can sit far down the list or inside a collapsed group with no indicator on the group header, the 56 px icon rail, or the keyboard.

## What Changes

- Add a compact, collapsible `"Replied"` strip directly beneath `"Needs you"` (above the divider and groups) whenever any sidebar session is `DoneUnread`, keeping amber `"Needs you"` visually singular while surfacing all unread replies in one click.
- Show a steady accent-blue unread dot and left bar on collapsed group headers (when not already amber for needs-you) and a steady accent-blue unread dot on unread session marks and collapsed-group chips in the 56 px icon rail, with zero added animation wakeups.
- Add `Shortcut::NextReplied` (`⌘K` on macOS, `Ctrl+Shift+K` on Linux and Windows) right beside `NextNeedingYou` (`⌘J` / `Ctrl+Shift+J`) to jump directly to the next unread reply.

## Non-goals

- Protocol changes (stays on Protocol 17) or changing Android's existing `Home.alerts` layout.
- Adding pulsing animations for unread replies (keeps idle wakeup rate unchanged).

## Capabilities

No new capabilities added (`database`, `deployed` unchanged).
