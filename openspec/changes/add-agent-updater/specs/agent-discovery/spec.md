## ADDED Requirements

### Requirement: Agent CLI update planning and local interactive update
The system SHALL detect each installed agent CLI's install method (Homebrew, global npm with writeability-based `sudo` detection, Node version manager, native self-updater, or settings pin), warn on shadowed installs and active sessions without blocking, and allow local desktop hosts to run the update inside an ephemeral interactive terminal followed by an agent contract check.

#### Scenario: Global npm install in non-writable prefix
- **WHEN** Codex is resolved inside a non-writable system `node_modules` folder
- **THEN** the update plan selects global npm with `sudo` and presents the exact command to run or copy

#### Scenario: Homebrew or user-owned Node manager install
- **WHEN** an agent is installed via Homebrew or under `~/.nvm`
- **THEN** the update plan selects the matching Homebrew or user-level manager command without `sudo`

#### Scenario: Active sessions warning
- **WHEN** the owner opens the updater while sessions for that agent are live
- **THEN** the modal warns how many sessions are running or working and still allows proceeding

#### Scenario: Remote or Windows client
- **WHEN** the owner inspects a remote host or runs on Windows without a local host
- **THEN** in-app execution is disabled and the modal shows the command to copy on the host machine
