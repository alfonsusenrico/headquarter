## ADDED Requirements

### Requirement: Chunked session listing at scale
When a host's session catalog exceeds a single frame threshold, the host SHALL stream the list as sequential `SessionsChunk` frames each bounded below `MAX_PAYLOAD`, terminating with `done: true`, and clients SHALL reassemble all chunks transparently.

#### Scenario: Five thousand sessions listed without hitting MAX_PAYLOAD
- **WHEN** a host holds 5,000 sessions in its index and a client sends `Request::List`
- **THEN** the host streams multiple `SessionsChunk` frames below `MAX_PAYLOAD` ending with `done: true` and the client receives all 5,000 sessions and all groups

### Requirement: Relocating moved session folders and configured launch arguments
The host SHALL report whether each session's folder currently exists (`folder_exists`), SHALL allow `Resume` with a new `cwd` to update the stored folder and resume Codex and Antigravity sessions, SHALL refuse relocating Claude Code sessions with an explanation without modifying `~/.claude`, and SHALL apply configured `[agents.<id>] extra_args` when starting or resuming agents.

#### Scenario: Relocating a moved Codex or Antigravity session
- **WHEN** a Codex or Antigravity session's original folder is moved and the owner resumes it with the new folder path
- **THEN** the host updates the stored folder path and resumes the conversation in the new folder

#### Scenario: Refusing relocation for path-locked Claude Code
- **WHEN** the owner asks to resume a Claude Code session with a different folder path
- **THEN** the host refuses with an explanation that Claude Code ties conversations to their original folder and leaves `~/.claude` untouched
