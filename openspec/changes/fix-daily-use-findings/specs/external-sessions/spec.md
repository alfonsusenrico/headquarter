## ADDED Requirements

### Requirement: A hosted running session is never elsewhere
The host SHALL NOT mark a session that runs in this host as running elsewhere, even when another process outside Headquarter holds the same conversation, and SHALL NOT count that process's hooks as the session's own.

#### Scenario: Claude Code's daemon copy
- **WHEN** a hosted Claude Code session is working and Claude Code's daemon holds a copy of the same conversation
- **THEN** the sidebar shows the hosted session's own status, not the blank elsewhere state

#### Scenario: Hooks from the copy
- **WHEN** the copy sends a prompt hook carrying the hosted session's id
- **THEN** the hosted session's status does not change
