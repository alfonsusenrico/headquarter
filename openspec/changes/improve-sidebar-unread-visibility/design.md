# Design

## D1. Shared `done_unread` & `replied` layout (`hq-protocol`)
- `hq_protocol::sidebar::done_unread(session)` is true for live, non-starting, non-external sessions in `Status::DoneUnread`.
- `Layout::replied` collects sidebar `done_unread` sessions newest-first (`Reverse(last_activity_at)`, `id`), and `GroupSection::unread` counts `done_unread` sessions per group.

## D2. Compact collapsible "Replied" strip (`hq-app`, Option A)
- `Section::Replied` and `Item::RepliedHeader { count, collapsed }` appear right below `Needs you` (above `Item::Divider`) only while at least one sidebar session is `DoneUnread`.
- Clicking the `"Replied"` header toggles `Workspace::replied_collapsed` in memory so large bursts of replies fold into one line without crowding groups.
- Rows in `Section::Replied` keep their age and bold title and are not drop targets. Opening a replied session clears its unread state and removes it from `"Replied"`.

## D3. Collapsed groups, 56 px icon rail, and `NextReplied` shortcut
- Collapsed group headers with `unread > 0` and `needing == 0` render a steady 7 px accent-blue dot, 2 px accent-blue left edge, and `"N unread"` tooltip. Groups with both keep amber priority and note both counts in the tooltip.
- In the 56 px icon rail, `rail_items` omits duplicate `Section::Replied` rows; unread session marks show a steady accent-blue top-right dot (`"Unread reply"` tooltip) and collapsed-group chips show a steady accent-blue dot when `!waiting && unread > 0`.
- `Shortcut::NextReplied` binds `"k"` (`⌘K` / `Ctrl+Shift+K`) beside `NextNeedingYou` (`"j"`), cycling through `model::next_replied(&self.sessions, self.shown_id())`.
