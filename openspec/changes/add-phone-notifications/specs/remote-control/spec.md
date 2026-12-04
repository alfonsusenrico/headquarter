## ADDED Requirements

### Requirement: Host tracks the last device used
The host SHALL identify each client as local or by its paired device's unique endpoint identity and kind (`phone` or `desktop`), SHALL record the last device used on intentional owner interaction, SHALL ignore automatic background traffic and terminal query replies, and SHALL push `LastDevice` updates to subscribed clients when ownership changes.

#### Scenario: Paired desktop suppresses phone
- **WHEN** a paired phone interacted with the host, and a paired Windows desktop then clicks or types in a session
- **THEN** the host updates the last device used to that paired desktop and sends `LastDevice { here: false }` to the phone

#### Scenario: Two paired phones
- **WHEN** Phone A interacted last and Phone B is also paired
- **THEN** the host reports `LastDevice { here: true }` to Phone A and `LastDevice { here: false }` to Phone B

#### Scenario: Background refresh leaves last device unchanged
- **WHEN** a paired phone interacted last and the local desktop app polls `Usage` or `Resources` without owner input
- **THEN** the host keeps the phone as the last device used

## MODIFIED Requirements

### Requirement: What a phone may do
The system SHALL let a paired phone list and follow sessions, open and type into them, resize, resume inactive sessions, add past conversations, open a session's shell, mark sessions seen, read usage, send images to a session, and report owner interaction (`Interact`), and SHALL refuse every other request, keeping the connection.

#### Scenario: Typing
- **WHEN** a paired phone attaches to a session and sends text
- **THEN** the agent receives it as typed

#### Scenario: Reporting interaction
- **WHEN** a paired phone sends `Interact`
- **THEN** the host accepts it and records that phone as the last device used

#### Scenario: Refused request
- **WHEN** a paired phone asks to start a new session, rename, close or remove one, edit a group, close a shell or stop the host
- **THEN** the host answers with a refusal, nothing changes, and the phone stays connected

#### Scenario: Sending an image
- **WHEN** a paired phone uploads a screenshot to one of the host's sessions
- **THEN** the host saves it and answers with its path, and the phone stays connected
