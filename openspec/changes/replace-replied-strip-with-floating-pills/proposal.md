# Replace Replied strip with viewport-aware floating pills and background-unread marks

Status: approved by the owner on 2026-12-08 (`research/notes/2026-12-08-v060-post-soak-audit.md`, PR 4).

## Why

1. Putting unread replies in a pinned `"Replied"` strip right beside `"Needs you"` visually crowded `"Needs you"` and duplicated rows that were already visible in the sidebar.
2. When a session with active background work (such as Claude background tasks/subagents) also finished a main-agent reply (`Status::DoneUnread` + `Beside::Background`), the teal `"background"` glyph completely hid the unread reply indicator.

## What Changes

- Remove the pinned `"Replied"` strip above groups while keeping `"Needs you"` pinned and keeping `Cmd+K` / `Ctrl+Shift+K` (`NextReplied`).
- Show centered floating top (`↑ N replied`) and/or bottom (`↓ N replied`) pills over the sidebar list ONLY when unread session rows or collapsed groups containing unread rows are scrolled outside the current viewport; clicking scrolls to and opens the nearest off-screen replied session in that direction (expanding a collapsed group if needed).
- Implement Option A for `background` + `DoneUnread`: show the bold title, teal `"background"` label, and an unread accent dot on the background glyph simultaneously until the owner views the session (and count it in off-screen replied pills), then settle back to calm `"background"`.

## Non-goals

- Changing OS push notification suppression rules for active background work (`notifications::PendingReplies`).
- Protocol changes (stays on Protocol 18).

## Capabilities

No new capabilities added (`database`, `deployed` unchanged).
