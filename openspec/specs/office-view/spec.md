# office-view Specification

## Purpose
Shows every sidebar session as a person in a small pixel-art office over the terminal pane, one room per group, so the owner sees at a glance who works, who waits for them and who is away, and can open a session from there. It shows only what the sidebar already knows and stores nothing.

## Requirements

### Requirement: Opening and leaving the office
The app SHALL show the office in place of the terminal pane, beside the sidebar, on Cmd-3 (Ctrl-Shift-3 on Linux and Windows), from a button in the full sidebar and in the icon rail, and from Window ▸ Office on macOS. The same shortcut or button, or Escape while the office has the keyboard, SHALL return to what the pane showed before. The shown session SHALL stay attached meanwhile.

#### Scenario: A look and back
- **WHEN** the owner presses Cmd-3 while a session's terminal is shown, and presses it again
- **THEN** the office replaces the terminal, then the same terminal returns with the keyboard and any output written meanwhile

#### Scenario: Typing in the office
- **WHEN** the office is shown and the owner types letters
- **THEN** no agent or shell receives them

#### Scenario: Opened from elsewhere
- **WHEN** the office is shown and the owner opens a session from the sidebar, a notification or a shortcut, including the session that was shown before
- **THEN** the office closes and that session is shown

#### Scenario: A reply behind the office
- **WHEN** the office is shown and the session behind it finishes a turn
- **THEN** the session becomes idle not read yet and stays so until the owner opens it

#### Scenario: Restart
- **WHEN** the app is closed while the office is shown and opened again
- **THEN** the app starts on the last session, not on the office

### Requirement: Rooms and people from the sidebar
The office SHALL show one room for each sidebar group, in sidebar order and with its name and colour, whether or not the group is folded, and an "Ungrouped" room only when a sidebar session has no group. It SHALL show each sidebar session of every host exactly once, as a person or as a lit window at home, and SHALL follow changes to sessions and groups without being reopened.

#### Scenario: Two hosts
- **WHEN** the Mac and a paired server both have a group "ops"
- **THEN** the office has one "ops" room holding the people of both

#### Scenario: Needs you
- **WHEN** a session is listed in both "Needs you" and its group in the sidebar
- **THEN** the office shows one person for it

#### Scenario: A new session
- **WHEN** a session is added to a group while the office is shown
- **THEN** a person walks in from home to a desk in that room

#### Scenario: Removed
- **WHEN** a session is removed from the sidebar
- **THEN** its person and its desk are gone

#### Scenario: Nothing to show
- **WHEN** the sidebar has no sessions
- **THEN** the office is empty and says how to start a session

### Requirement: People show their session's state
The office SHALL place and draw each person by the status the sidebar gives the session, telling states apart by place, pose or symbol and never by colour alone: working at a desk with a lit screen, needing the owner in "Your office" with a "?" for a question and a "!" otherwise, not read yet at the desk with an envelope, idle in the shared areas, inactive at home, and starting at a desk with a dark screen. Background agents and commands SHALL show at the session's desk.

#### Scenario: Permission prompt
- **WHEN** a working session asks for permission
- **THEN** its person walks to "Your office" and joins the end of the queue with a "!"

#### Scenario: Answered
- **WHEN** the owner answers and the agent resumes work
- **THEN** its person walks back to the desk and works

#### Scenario: Idle
- **WHEN** a session becomes idle
- **THEN** its person leaves the desk for a shared area, and now and then moves to another

#### Scenario: Quit
- **WHEN** a session's agent is quit
- **THEN** its person walks home and becomes a lit window, and the desk is free for others

#### Scenario: Full queue
- **WHEN** more sessions need the owner than "Your office" has places
- **THEN** the rest wait at their own desks with the same symbol

#### Scenario: Idle with background work
- **WHEN** an idle session still has two background agents running
- **THEN** two small robots work at its desk while its person is elsewhere

### Requirement: States the office must not misreport
The office SHALL show a session running in another terminal outside the building, labelled "ext" and without a status, SHALL show people whose host cannot be reached greyed and still, SHALL mark a session open on a phone, and SHALL mark an agy plan waiting for review.

#### Scenario: Working in another terminal
- **WHEN** a sidebar session's agent works or asks for permission in another terminal
- **THEN** its person stands outside labelled "ext", not at a desk and not in "Your office"

#### Scenario: Connection lost
- **WHEN** the connection to a paired server drops
- **THEN** its people stay where they are, greyed and still, and take their places again when it returns

### Requirement: Opening a session from the office
The office SHALL show a card with the session's name, agent, group, state and age when the pointer is over a person or a lit window, and SHALL open the session when that person or window is clicked. The arrow keys SHALL move between people, and Enter SHALL open the chosen one. Opening an inactive session SHALL show it with "Resume Session" and SHALL NOT start its agent.

#### Scenario: Click
- **WHEN** the owner clicks a person waiting in "Your office"
- **THEN** the office closes and that session's terminal is shown with the keyboard

#### Scenario: Keyboard only
- **WHEN** the owner presses Cmd-3, moves to a person with the arrow keys and presses Enter
- **THEN** that session is shown

#### Scenario: Someone at home
- **WHEN** the owner clicks a lit window at home
- **THEN** the pane shows that inactive session with "Resume Session", and no agent starts

#### Scenario: Dragging
- **WHEN** the office does not fit the pane and the owner drags across a person
- **THEN** the view moves and no session opens

### Requirement: Office motion within a frame budget
The office SHALL draw at most 12 frames a second for its motion, only while it is shown in a visible window, whether or not any agent is working. It SHALL draw none while it is closed or the window is hidden. When the app knows the operating system asks for reduced motion, the office SHALL be a still picture that changes only when a session or group does.

#### Scenario: Everyone idle
- **WHEN** the office is shown and no session is working
- **THEN** people and animals still move, and the app draws at most 12 frames a second for them

#### Scenario: Closed
- **WHEN** the owner leaves the office
- **THEN** the app draws no frames for it

#### Scenario: Window hidden
- **WHEN** the window is hidden or minimised while the office is shown, and later shown again
- **THEN** the office draws nothing while hidden, and on return shows everyone where their session's state now places them

#### Scenario: Reduced motion
- **WHEN** macOS asks for reduced motion and a session becomes idle
- **THEN** its person appears in a shared area without walking, and nothing else moves

### Requirement: Sharp in both themes
The office SHALL draw its artwork at a whole number of device pixels per art pixel, without smoothing, fitted to the pane unless the owner zooms, and SHALL use artwork colours designed for the dark or the light mode of the current theme.

#### Scenario: Another display
- **WHEN** the window moves from a Retina display to one at scale factor 1
- **THEN** the artwork is redrawn for that display and stays sharp

#### Scenario: Theme change
- **WHEN** the owner switches from a dark theme to a light one while the office is shown
- **THEN** the office changes to its light colours, and its names and signs stay readable

### Requirement: The office keeps nothing
The app SHALL NOT store or log anything about what the office shows, including names, titles, folders and states.

#### Scenario: After use
- **WHEN** the owner uses the office and quits the app
- **THEN** the data folder and the log hold no name, title or folder written because of the office
