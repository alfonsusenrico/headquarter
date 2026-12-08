## MODIFIED Requirements

### Requirement: Owner's own settings preserved
The system SHALL keep the owner's existing hooks, notify program, and status line working in sessions it launches.

#### Scenario: Owner has a custom status line
- **WHEN** the owner's Claude or Antigravity CLI settings define an enabled status line command and a session is launched through the system
- **THEN** the owner sees the same status line output as without the system

#### Scenario: Owner has a Codex notify program
- **WHEN** the owner's Codex configuration defines a notify program and a session is launched through the system
- **THEN** the owner's notify program still receives each turn-complete notification

### Requirement: Background work beside the status
The system SHALL show "background" for a session at its prompt while work its agent started still runs (background agents, commands and monitors, from what the agent reports and the processes those commands started), with each kind's count and the newest agent's title in the session header, the Usage window and the phone's session header. Needs you SHALL always win, and an unknown or unreadable signal SHALL add nothing.

#### Scenario: Claude background work after the turn
- **WHEN** a Claude Code session ends its turn while a background agent and two background shell commands it started still run
- **THEN** its row says "background", and its header shows "1 agent" and "2 shells" with the agent's title

#### Scenario: Antigravity running subagents and background tasks
- **WHEN** an Antigravity CLI session reports running subagents or background tasks through its per-session status line
- **THEN** the host records those counts and the newest running subagent's role/name in the session's background work summary

#### Scenario: The commands end
- **WHEN** those commands' processes exit and the agent finishes
- **THEN** the row shows its age and glyph again

#### Scenario: Helpers are not background work
- **WHEN** a session at its prompt has MCP servers or other helper processes running
- **THEN** the row shows its age, not "background"

#### Scenario: Needs you during background work
- **WHEN** a session with background work asks for permission
- **THEN** it shows needs you
