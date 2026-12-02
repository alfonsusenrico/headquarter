## ADDED Requirements

### Requirement: Shortcuts with shifted keys on Windows
On Windows the app SHALL run every shortcut in the Keyboard Shortcuts window for Ctrl+Shift with its key, including digits and punctuation that Windows reports as their shifted character without Shift.

#### Scenario: Keyboard Shortcuts window
- **WHEN** the owner presses Ctrl+Shift+/ on Windows
- **THEN** the Keyboard Shortcuts window opens

#### Scenario: Focus keys
- **WHEN** the owner presses Ctrl+Shift+1, then Ctrl+Shift+2 on Windows
- **THEN** focus moves to the sidebar, then to the terminal

### Requirement: The pane header moves the window on Windows
On Windows the agent pane's header SHALL move the window when dragged and maximize it when double-clicked, while its clickable parts and the window buttons SHALL keep their own clicks.

#### Scenario: Dragging the header
- **WHEN** the owner drags an empty part of the pane header, then double-clicks it
- **THEN** the window moves, then maximizes

#### Scenario: Clicks in the header
- **WHEN** the owner clicks the folder, the usage meter, and the close button
- **THEN** each does its own action and the window does not move
