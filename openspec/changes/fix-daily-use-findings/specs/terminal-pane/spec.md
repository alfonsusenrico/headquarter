## ADDED Requirements

### Requirement: The pane after a lost link
When the link to a remote host is lost, the terminal pane SHALL show that it is reconnecting and SHALL NOT silently drop typed keys; once the link is back it SHALL show the session's current screen without garbled history from other sizes.

#### Scenario: Internet back after a minute
- **WHEN** the link is lost for 60 s while a session is shown, then returns
- **THEN** the pane shows reconnecting meanwhile, and afterwards the session's current screen, correctly drawn

#### Scenario: Typing while offline
- **WHEN** the owner types while the link is lost
- **THEN** the pane shows the keys were not sent

#### Scenario: Only the terminal stream closes
- **WHEN** a remote agent attachment loses its stream while the host's sidebar feed stays connected
- **THEN** the pane retries at its current size and consumes the new attachment's replay into a fresh terminal model
