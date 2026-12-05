# Design

Approved by owner on 2026-12-04 (Phase 4A coordinated Protocol 18 bundle).

## 1. Wire compaction and chunked `List` (Protocol 18)
- `PROTOCOL_VERSION = 18`.
- `SessionInfo` uses `#[serde(default, skip_serializing_if = "...")]` on optional and default-valued fields, trimming per-session JSON by ~40–50%.
- `SessionInfo.folder_exists: bool` (defaults to `true`, omitted on wire when `true`) is populated by the host using `Path::new(&row.cwd).is_dir()` (or `true` if `cwd` is empty).
- `Response::SessionsChunk { sessions: Vec<SessionInfo>, groups: Vec<GroupInfo>, done: bool }` streams catalogs when the catalog exceeds 200 sessions or 512 KiB serialized. Small catalogs continue sending a single `Response::Sessions` frame; all Protocol 18 clients (`hq-client`, `hq-cli`, `hq-mobile`, remote example) handle both `Sessions` and `SessionsChunk` until `done == true`.

## 2. Moved-folder recovery
- `Store::update_cwd(id, cwd)` updates the SQLite `sessions.cwd` column.
- `Request::Resume { session, term, cwd: Option<String> }` validates `cwd` exists as a directory:
  - For `Agent::Claude`, refuses (`ErrorCode::BadRequest`) explaining that Claude Code locks conversations to their original folder path (never mutating `~/.claude`).
  - For `Agent::Codex` and `Agent::Agy`, updates `sessions.cwd` via `Store::update_cwd` before spawning resume in the new folder.
- Desktop `OpenSessions` keeps all offered sessions, hides `!folder_exists` by default, and exposes a footer toggle `"Show moved folders (N)"` tagging them `"Moved"`.
- Desktop inactive pane uses `!session.folder_exists` (working on remote hosts too) and offers `"Locate folder…"` (local directory picker) for `codex`/`agy` and a path-locked note for `claude`.

## 3. Configured default agent args
- `[agents.<id>] extra_args = [...]` in `config.toml` (schema key `agents.*.extra_args`).
- Appended to spawned agent arguments during `Host::create` and `Host::resume` (including host-restart auto-resumes), keeping owner runtime flags without storing prompts.
