## ADDED Requirements

### Requirement: Status changes are logged
The host SHALL log each change of a session's status with the session id, the old and new state and its source (OSC 7501, a named hook, or output activity), and each outside link or unlink with the session id, pid and kind, and SHALL log no titles, input or output.

#### Scenario: A turn
- **WHEN** a hosted session goes from idle to working through a prompt hook and back through OSC 7501
- **THEN** the log has two status lines naming those sources, with ids and states only

#### Scenario: No change
- **WHEN** a session reports the status it already has
- **THEN** no line is logged
