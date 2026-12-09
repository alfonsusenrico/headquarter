## MODIFIED Requirements

### Requirement: Session on the phone
The app SHALL open a session at the phone's width and resting keyboard-closed height, show its terminal with scrollback, and send typed text, Enter, and key-row keys. Opening or typing SHALL make the phone the device in use. Showing or hiding the keyboard SHALL pan a local viewport without sending PTY resizes, while pinch or rotation resizes SHALL settle first. Row layouts SHALL be reused when rows only move.

#### Scenario: Answering a prompt
- **WHEN** an agent shows a numbered permission prompt and the owner taps 1 in the key row
- **THEN** the agent receives the choice as if typed on the desktop

#### Scenario: Typing a message
- **WHEN** the owner types a message into the agent's box and taps ⏎ in the key row
- **THEN** the agent receives Enter after the typed text and sends the message

#### Scenario: Showing and hiding the keyboard
- **WHEN** the owner opens or closes the soft keyboard in an `agy` or other agent session on the phone
- **THEN** no PTY resize is sent to the agent, the agent does not re-render, and the terminal pans locally so the active prompt and cursor stay visible above the keyboard with taps and drags mapped to their full-grid rows

#### Scenario: Text size
- **WHEN** the owner pinches the terminal larger
- **THEN** the text grows, fewer columns fit, and once the pinch settles the agent redraws at the new width

#### Scenario: Fast output
- **WHEN** an agent prints lines quickly, so every row moves up each frame
- **THEN** the phone reuses the layouts of the rows that only moved and lays out only the new row

#### Scenario: Wide characters
- **WHEN** a row holds characters two cells wide, such as Chinese text
- **THEN** each part of the row still starts at its own column, as on the desktop
