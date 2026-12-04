## MODIFIED Requirements

### Requirement: Sidebar sections
The system SHALL show, from top to bottom, the "New group" line, a "Needs you" section while any sidebar session needs the owner, a collapsible "Replied" strip while any sidebar session is idle not read yet, the owner's groups in order, and ungrouped sessions under "Ungrouped" when any exist. Each group header SHALL show its count as "1 session" or "N sessions". Sessions needing the owner or unread SHALL also remain in their group or ungrouped list.

#### Scenario: Nothing needs the owner
- **WHEN** no sidebar session needs the owner or is unread
- **THEN** the sidebar has no "Needs you" or "Replied" section and starts with the first group

#### Scenario: Permission prompt in a group
- **WHEN** a session in the group "Backend" asks for permission
- **THEN** it is listed in "Needs you" and first under "Backend", and the "Backend" header still shows "3 sessions" without a needs-you count

#### Scenario: Answered
- **WHEN** the owner answers that prompt and the agent resumes work
- **THEN** the session leaves "Needs you" and stays under "Backend" showing working, above the sessions that are not working

#### Scenario: Unread reply in a long list
- **WHEN** a session in a group finishes a turn while another session is shown
- **THEN** it appears in the collapsible "Replied" strip above the groups and leaves the strip once opened and read

#### Scenario: Collapsing Replied
- **WHEN** five sessions have unread replies and the owner clicks the "Replied" header
- **THEN** the strip folds to a single header row showing "Replied 5" so groups stay in view

#### Scenario: No groups yet
- **WHEN** the owner has made no groups
- **THEN** the sidebar sessions are one list under the "Ungrouped" label: needing the owner, then working, then the rest, each by most recent activity first

#### Scenario: Every session in a group
- **WHEN** groups exist and no sidebar session is ungrouped
- **THEN** no "Ungrouped" label is shown

#### Scenario: Dragging out with nothing ungrouped
- **WHEN** every session is in a group and the owner drags one
- **THEN** an "Ungrouped" drop area appears for the length of the drag, and dropping there takes the session out of its group

#### Scenario: Row content
- **WHEN** a sidebar session is listed
- **THEN** its single row shows the agent's mark, its title, its age or status word, and its status glyph; a session running in another terminal shows the mark, the title, "ext" and its age only

#### Scenario: Folder on hover
- **WHEN** the pointer rests on a sidebar row
- **THEN** a tooltip shows only the session's full folder, with the home folder as `~`

### Requirement: Collapsible groups
The system SHALL let the owner collapse and expand groups and SHALL remember collapsed groups across restarts, while still indicating sessions that need the owner or have unread replies.

#### Scenario: Collapsed group needs the owner
- **WHEN** a group is collapsed and one of its sessions starts needing the owner
- **THEN** that session appears in the "Needs you" section, the collapsed header shows an amber dot that fades in and out and an amber bar on its left edge, and the header's tooltip says "1 needs you"

#### Scenario: Collapsed group has unread replies
- **WHEN** a group is collapsed, none of its sessions need the owner, and two have unread replies
- **THEN** the collapsed header shows a steady accent dot and left bar with a tooltip saying "2 unread", without adding animation frames

#### Scenario: Reduced motion
- **WHEN** the operating system asks for reduced motion and a collapsed group needs the owner
- **THEN** the amber dot and bar are shown without fading

#### Scenario: Expanded or answered
- **WHEN** the owner expands that group or answers the session
- **THEN** the dot and bar are gone

### Requirement: Icon rail
The system SHALL collapse the sidebar to an icon rail when dragged narrower than 180 px, double-clicked, or toggled with Cmd-B (Ctrl-Shift-B on Linux), showing every sidebar session as its agent's mark with an amber ring when needing the owner and a steady accent dot when unread, needs-you sessions first, collapsed groups as chips (with amber or accent dots), and the usage ring nearest its limit.

#### Scenario: Snapped to the rail
- **WHEN** the owner drags the divider to 150 pixels and releases it
- **THEN** the sidebar becomes the icon rail, and a restart keeps the rail

#### Scenario: Needs you in the rail
- **WHEN** a session needs the owner while the rail is shown
- **THEN** its mark is listed first with an amber ring, and hovering it shows its title and folder

#### Scenario: Unread reply in the rail
- **WHEN** a session has an unread reply while the rail is shown
- **THEN** its mark (or its collapsed group's chip) shows a steady accent dot without duplicating rows

#### Scenario: Usage from the rail
- **WHEN** the owner clicks the rail's usage ring
- **THEN** the usage details of every enabled agent open beside the rail

#### Scenario: Back to full
- **WHEN** the owner presses Cmd-B while the rail is shown
- **THEN** the full sidebar returns at its last width

#### Scenario: Linux shortcut
- **WHEN** the owner presses Ctrl-B in a terminal pane on Linux
- **THEN** the agent receives the key and the sidebar does not change

### Requirement: Keyboard navigation
The system SHALL let the owner move through the sidebar, open sessions, collapse groups, open "Add sessions", and jump to the next session needing them or the next unread reply using the keyboard alone, without taking keys the agents use. No key SHALL close or remove a session.

#### Scenario: Jump to the next session needing you
- **WHEN** two sessions need the owner and the owner presses the jump shortcut twice
- **THEN** the first and then the second of them is shown in the terminal pane

#### Scenario: Jump to the next unread reply
- **WHEN** two sessions have unread replies and the owner presses Cmd-K (Ctrl-Shift-K on Linux or Windows)
- **THEN** the newest unread reply opens in the terminal pane and marks read

#### Scenario: Linux shortcuts
- **WHEN** the owner presses Ctrl-N or Ctrl-J in a terminal pane on Linux
- **THEN** the agent receives the key and the app takes no action

#### Scenario: Delete pressed in the sidebar
- **WHEN** a session is selected in the sidebar and the owner presses Delete or Backspace
- **THEN** nothing is closed or removed
