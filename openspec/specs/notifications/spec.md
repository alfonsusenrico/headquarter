# notifications Specification

## Purpose
How Headquarter tells the owner, through the system's notifications, that a session in the sidebar needs them or has replied while they look elsewhere, and how one click takes them to it.

## Requirements

### Requirement: Notify when needed
The system SHALL show a system notification when a session in the sidebar starts needing the owner or finishes a turn, SHALL NOT notify about sessions outside the sidebar or about a session running in another terminal, and SHALL NOT notify about the session the owner is watching in the focused app: the shown session, with focus in its agent or its shell panel.

#### Scenario: Permission prompt while away
- **WHEN** the sidebar session "Fix login" asks for permission while the owner works in another app
- **THEN** a notification titled "Fix login" appears, reading "Claude needs your permission", with no folder

#### Scenario: A reply while away
- **WHEN** the Codex session "Release notes" finishes a turn while the owner works in another app
- **THEN** a notification titled "Release notes" appears, reading "Codex replied"

#### Scenario: Watching it
- **WHEN** the session finishes a turn while shown in the focused pane of the active window
- **THEN** no notification appears

#### Scenario: Watching from its shell panel
- **WHEN** the session finishes a turn while shown in the active window with focus in its shell panel
- **THEN** no notification appears

#### Scenario: Not in the sidebar
- **WHEN** a session outside the sidebar needs the owner
- **THEN** no notification appears

#### Scenario: App starts
- **WHEN** the app opens while sessions already need the owner
- **THEN** no notification appears for them until their status changes again

#### Scenario: Asking in another terminal
- **WHEN** a sidebar session running in another terminal asks for permission there
- **THEN** no notification is shown

#### Scenario: Session never renamed
- **WHEN** a session the owner never renamed, which the sidebar shows as "Fixing Unresponsive Docker Daemon", finishes a turn while the owner works elsewhere
- **THEN** the notification is titled "Fixing Unresponsive Docker Daemon", not the session's id

### Requirement: Open from a notification
The system SHALL bring the app forward with the notified session shown when the owner clicks its notification.

#### Scenario: Click
- **WHEN** the owner clicks the "needs you" notification for a session
- **THEN** the app comes forward showing that session in the terminal pane

### Requirement: One notification per session
The system SHALL replace a session's earlier notification with its newer one.

#### Scenario: Replied after asking
- **WHEN** a session needed the owner, was answered, and then finished its turn while the owner was away
- **THEN** only the "replied" notification remains for it

### Requirement: Unavailable notifications are explained
The system SHALL tell the owner once when notifications cannot be shown, such as when the app runs outside an app bundle on macOS.

#### Scenario: Bare binary on macOS
- **WHEN** the app runs from `cargo run` on macOS
- **THEN** the sidebar notes once that notifications need the installed app

### Requirement: Start failures are notified
The system SHALL show one system notification for each sidebar session that could not start with the host, titled as the sidebar shows the session, giving the reason, and SHALL show it when the app next connects if the app was not running at the time.

#### Scenario: Folder gone
- **WHEN** the host starts and the folder of the sidebar session "Fix login" no longer exists
- **THEN** a notification titled "Fix login" reads "Couldn't start:" followed by the reason naming the missing folder, and the session is inactive

#### Scenario: Told once
- **WHEN** the owner has been notified about a start failure and the app restarts while the host keeps running
- **THEN** no second notification appears for it

### Requirement: A reply notifies once the session settles
The system SHALL post a "replied" notification only once the session has stayed unread, with no background work showing, for 10 seconds, and SHALL post none if in that time it works again, needs the owner, is read, or leaves the sidebar. Background work that ends while the session is unread SHALL start the 10 seconds then.

#### Scenario: A plain reply
- **WHEN** the Codex session "Release notes" finishes a turn while the owner works in another app and stays at its prompt
- **THEN** a notification reading "Codex replied" appears 10 seconds later

#### Scenario: Background work still runs
- **WHEN** a Claude Code session ends its turn while a background agent it started still runs
- **THEN** no notification appears, and "Claude replied" appears 10 seconds after the agent ends if the session stays at its prompt

#### Scenario: The agent carries on
- **WHEN** a session finishes a turn and starts working again 4 seconds later without the owner
- **THEN** no notification appears for that turn

### Requirement: Notifications from every host
The app SHALL notify about sessions of every connected host, by the same rules as for this computer's, and SHALL name the host in a notification about a session on another computer. Clicking it SHALL show that session.

#### Scenario: The server's agent needs the owner
- **WHEN** the health agent on the server asks for permission while the owner works in another app on the Mac
- **THEN** a notification names the session and "server", and clicking it shows the session's terminal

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
