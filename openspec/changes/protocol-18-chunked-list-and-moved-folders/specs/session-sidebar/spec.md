## ADDED Requirements

### Requirement: Opt-in moved folder visibility and recovery
Open Sessions SHALL hide sessions whose folder no longer exists by default and SHALL offer an opt-in toggle to reveal them tagged as "Moved"; the inactive session pane SHALL use the host's `folder_exists` flag and offer "Locate folder…" for Codex and Antigravity sessions on a local host while explaining Claude Code's path lock.

#### Scenario: Revealing moved sessions in Open Sessions
- **WHEN** past conversations exist whose original folders were moved or renamed
- **THEN** they are hidden by default in Open Sessions and appear tagged "Moved" once the owner enables "Show moved folders"
