## MODIFIED Requirements

### Requirement: Connected only while on screen
The app SHALL connect while it is on screen, and reconnect by itself when it returns or when the connection drops, keeping the last known list readable while it reconnects. When leaving the screen, if phone notifications are enabled, notification permission is granted, and this phone is the selected computer's last device used, the app SHALL switch the link to background mode (`visible = false`) under a silent foreground service so alerts arrive while backgrounded or locked, and SHALL disconnect and stop that service immediately once another device becomes the last device used. Otherwise, the app SHALL disconnect 30 seconds after leaving the screen. Its banner SHALL say "Reconnecting to <computer>…" while it retries, and "<computer> is offline" once the computer has not answered for 2 minutes, each followed by the list's age when the phone has a list.

#### Scenario: Network lost
- **WHEN** the phone loses its network while showing home
- **THEN** the app shows Reconnecting with the last known list dimmed and its age, and resumes once the network returns

#### Scenario: Background
- **WHEN** notifications are off (or desktop was used last) and the owner leaves the app for a minute
- **THEN** the computer no longer lists the phone as connected, no foreground service runs, and returning reconnects it

#### Scenario: Background while phone is last device used
- **WHEN** notifications are on, the phone was used last, and the owner switches apps or locks the phone
- **THEN** the silent watching service keeps the link open with `visible = false` and posts alerts as they arrive, and stops itself as soon as desktop takes over

#### Scenario: Computer turned off
- **WHEN** the phone has tried for more than 2 minutes to reach "MacBook", whose list it last had 5 minutes ago
- **THEN** the banner reads "MacBook is offline · 5m"

## ADDED Requirements

### Requirement: Phone notification permission, channels and lock-screen privacy
The app SHALL offer notification toggles in Settings (master toggle off by default until enabled; Needs you and Replies toggles on by default), SHALL request Android 13+ notification permission only when enabling notifications, SHALL respect system Do Not Disturb, SHALL redact session titles on the lock screen when App Lock is enabled, and SHALL NOT persist notification titles or log session names.

#### Scenario: Android 13+ permission refused
- **WHEN** the owner enables notifications on Android 13 or later and refuses the system permission
- **THEN** notifications stay off, no foreground service starts, and Settings explains how to grant permission

#### Scenario: App Lock enabled on locked phone
- **WHEN** App Lock is on, the phone is locked, and a session needs the owner
- **THEN** the lock screen shows a generic Headquarter alert without revealing the session's title until unlocked

#### Scenario: Do Not Disturb active
- **WHEN** the phone's system Do Not Disturb is active and an agent replies
- **THEN** the app posts through the normal alert channel without bypassing Do Not Disturb
