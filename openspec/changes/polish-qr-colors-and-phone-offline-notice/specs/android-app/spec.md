## MODIFIED Requirements

### Requirement: Connected only while on screen
The app SHALL connect while on screen and reconnect automatically, keeping the last known list readable. When backgrounded, it SHALL disconnect after 30 s unless notifications are on, permitted, and this phone is the host's last device used; then a silent foreground service SHALL keep a `visible = false` link until another device takes over. Its banner SHALL say "Reconnecting to <computer>…" while retrying, and "<computer> is offline" after 45 seconds (with the computer row reading "offline"), with the list's age.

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
- **WHEN** the phone has tried for more than 45 seconds to reach "MacBook", whose list it last had 5 minutes ago
- **THEN** the banner reads "MacBook is offline · 5m" and the computer row reads "offline"
