## MODIFIED Requirements

### Requirement: Links
The system SHALL underline clickable links under the pointer with a hand pointer, show an AA-contrast preview pill, and handle clicks without sending them to the agent. Links SHALL include `http`/`https` URLs and, on local desktop sessions, local `file:` URIs (OSC 8 or plain text). Regular local files and folders SHALL open in the default app, while apps, installers, and executables SHALL reveal in the file manager. Catch-up snapshots SHALL preserve OSC 8 hyperlinks.

#### Scenario: Plain address
- **WHEN** the shell prints `see https://example.com/docs.` and the owner clicks the address
- **THEN** `https://example.com/docs` opens in the browser, without the full stop, and the shell receives nothing

#### Scenario: Wrapped link from an agent
- **WHEN** Claude Code prints a link it wraps over two rows and the owner hovers the second row
- **THEN** both rows of the link are underlined and a click opens the full address

#### Scenario: Not a web link
- **WHEN** an agent marks up an unsupported scheme (such as `ftp:` or `ssh:`) or a `file:` link in a remote session and the owner clicks it
- **THEN** nothing opens and the click goes where a click on plain text goes

#### Scenario: Local file link opens in default app
- **WHEN** an agent marks up a local `file:` link to an existing document, image, video, source file, or folder (including spaces or `#L10-L20` / `:10:5` suffixes) in a local desktop session and the owner clicks it
- **THEN** the target path opens in the OS default app and the agent receives nothing

#### Scenario: Executable or app bundle reveals in file manager
- **WHEN** a local `file:` link targets an application bundle (`.app`), installer, launcher script, extensionless executable, native binary, or a symlink pointing to one
- **THEN** the canonical target is revealed in Finder, Explorer, or the system file manager instead of being executed, and the pane shows a confirmation note

#### Scenario: Hovered link preview pill
- **WHEN** the owner hovers any clickable web or local file link in the terminal pane
- **THEN** a truncated AA-contrast preview pill shows the destination URL or `~`-shortened local path without obscuring links near the bottom rows

#### Scenario: OSC 8 links survive catch-up replay
- **WHEN** an agent prints OSC 8 hyperlinks and the owner switches away and reattaches to that session
- **THEN** the catch-up snapshot replays the OSC 8 hyperlinks so they remain clickable

#### Scenario: Dragging from a link
- **WHEN** the owner presses on a link and drags across the text beside it
- **THEN** the text is selected and copied as with any drag, and the link does not open
