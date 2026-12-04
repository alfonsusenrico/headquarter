## ADDED Requirements

### Requirement: Discoverable header controls
The desktop session header SHALL show a shell toggle button (`>_`) for live hosted sessions and a keyboard shortcuts button (`?`) at its right end (left of Windows' caption buttons and occluded from window drag), highlighting the shell button while that session's shell panel is open.

#### Scenario: Opening shell from the header
- **WHEN** the owner views a live hosted session on Windows, macOS, or Linux and clicks the `>_` button in the session header
- **THEN** the session's built-in shell panel toggles open or closed just as with the shell shortcut, and the button highlights while open

#### Scenario: Opening shortcuts from the header
- **WHEN** the owner clicks the `?` button in the session header
- **THEN** the Keyboard Shortcuts window opens without starting a window drag
