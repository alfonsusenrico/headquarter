## ADDED Requirements

### Requirement: Phone notifications follow the last device used
The system SHALL deliver desktop-equivalent notifications (`needs you`, settled `replied`, and host `start failure`) on a paired phone, including while the phone app is backgrounded or locked, ONLY when that phone was the last Headquarter device the owner interacted with on that host, and SHALL suppress phone notifications as soon as the owner interacts with Headquarter on any desktop (local or paired remote) or on another phone.

#### Scenario: Phone used last, then locked
- **WHEN** the owner replies to a session on the phone, locks the phone, and a sidebar session asks for permission
- **THEN** the phone shows a notification titled with the session's sidebar title and reading `"<Agent> needs your permission"`, with no folder, prompt text, or model output

#### Scenario: Desktop takes over
- **WHEN** the phone was the last device used, the owner then clicks or types in Headquarter on their Mac or paired Windows PC, and a session finishes a turn 15 seconds later
- **THEN** the phone posts no notification and ends its background watching service

#### Scenario: Automatic background traffic does not steal focus
- **WHEN** the phone was the last device used and an unattended desktop app reconnects or refreshes usage in the background
- **THEN** the phone remains the last device used and continues receiving notifications

#### Scenario: Replied settles on the phone
- **WHEN** the phone is the last device used and backgrounded, and a sidebar session ends its turn and stays unread with no background work for 10 seconds
- **THEN** the phone posts `"<Agent> replied"` 10 seconds later, and posts nothing if the agent starts working again within those 10 seconds

#### Scenario: Watching on the phone
- **WHEN** the owner is viewing the open session in the foreground on the phone and it finishes a turn
- **THEN** no phone notification appears for that session

### Requirement: Opening and clearing phone notifications
Tapping a phone notification SHALL open Headquarter directly to that session (after App Lock unlock if enabled), and resolving or reading the session on any device SHALL dismiss that session's notification on the phone.

#### Scenario: Tap to open
- **WHEN** the owner taps a `"needs you"` notification for `"Fix login"` on the phone
- **THEN** Headquarter opens showing `"Fix login"` (prompting for biometric/PIN unlock first if App Lock is on)

#### Scenario: Answered on the desktop
- **WHEN** `"Fix login"` posted a notification on the phone and the owner answers or reads `"Fix login"` on the desktop
- **THEN** the phone dismisses the notification for `"Fix login"`

### Requirement: Plans to review stay quiet
The system SHALL NOT post a `"replied"` notification on desktop or phone for a session showing `"review"` (an `agy` plan awaiting review).

#### Scenario: Antigravity plan review
- **WHEN** an `agy` session ends its turn with `"Approve plan"` while the owner is away
- **THEN** neither the desktop nor the phone posts a `"replied"` notification
