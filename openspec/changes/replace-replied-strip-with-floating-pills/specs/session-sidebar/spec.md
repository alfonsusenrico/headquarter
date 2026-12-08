## MODIFIED Requirements

### Requirement: Sidebar sections
The system SHALL show, from top to bottom, the "New group" line, a "Needs you" section only while a sidebar session needs the owner, the owner's groups in order, and ungrouped sessions under "Ungrouped" when any exist. Each group header SHALL show its count as "1 session" or "N sessions". Unread replies SHALL NOT be duplicated into a top strip; instead, centered floating pills at the top or bottom of the sidebar list SHALL appear only when unread rows or collapsed groups with unread replies are scrolled off-screen.

#### Scenario: Nothing needs the owner
- **WHEN** no sidebar session needs the owner
- **THEN** the sidebar has no "Needs you" section and starts with the first group

#### Scenario: Permission prompt in a group
- **WHEN** a session in the group "Backend" asks for permission
- **THEN** it is listed in "Needs you" and first under "Backend", and the "Backend" header still shows "3 sessions" without a needs-you count

#### Scenario: Answered
- **WHEN** the owner answers that prompt and the agent resumes work
- **THEN** the session leaves "Needs you" and stays under "Backend" showing working, above the sessions that are not working

#### Scenario: Unread reply visible in the list
- **WHEN** a session finishes a turn and its row is currently visible inside the sidebar viewport
- **THEN** its row shows the bold title and unread glyph in place, and no floating replied pill appears

#### Scenario: Unread replies scrolled off-screen
- **WHEN** one or more unread sessions (or collapsed groups with unread sessions) are scrolled above or below the sidebar viewport
- **THEN** a centered floating pill ("↑ N replied" at the top or "↓ N replied" at the bottom) appears, and clicking it scrolls to and opens the nearest off-screen replied session in that direction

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

### Requirement: Status by shape
The system SHALL mark needs you, idle not read yet, and idle with glyphs differing in shape as well as colour: an amber ring, a filled speech bubble with a dot, an outlined speech bubble. Working and starting SHALL show their word in the accent colour with three dots lit in turn, and no glyph. Inactive SHALL show a crescent moon with a dimmed title and age. Idle-not-read-yet sessions SHALL have a bold title until seen, and when a session also has active background work it SHALL show the bold title, teal "background" label, and unread accent dot on its background glyph simultaneously until seen.

#### Scenario: Finished while away
- **WHEN** a sidebar session finishes a turn while another session is shown
- **THEN** its row shows the filled speech bubble with a dot and a bold title

#### Scenario: Finished with background work still running
- **WHEN** a sidebar session finishes a main-agent reply while background work is still running
- **THEN** its row shows a bold title, the teal "background" label, and the background glyph with an accent unread dot until opened and seen, then settles back to calm "background"

#### Scenario: Seen
- **WHEN** the owner opens that session in the terminal pane with the app focused
- **THEN** it becomes idle, with the muted speech bubble and a regular title

#### Scenario: Finished while watched
- **WHEN** the session shown in the focused pane finishes a turn
- **THEN** it becomes idle without passing through idle not read yet

#### Scenario: Watched from its shell panel
- **WHEN** the owner works in the shown session's shell panel with the app focused and the session finishes a turn, or the owner moves focus into that shell panel while the session is idle not read yet
- **THEN** it becomes idle, without a bold title

#### Scenario: Working
- **WHEN** a sidebar session is working
- **THEN** its row shows "working" in the accent colour with three dots lighting one after another, right-aligned where the other rows' glyphs end, and no glyph

#### Scenario: Inactive
- **WHEN** a sidebar session's agent was quit
- **THEN** its row shows a crescent moon where the status glyph goes, with its title and age dimmed

#### Scenario: Starting with the host
- **WHEN** the host starts with three sessions to start
- **THEN** all three rows show "starting" with its stepping dots, right-aligned where the other rows' glyphs end, with no glyph, and each switches to its own status as its agent becomes ready, one after another
