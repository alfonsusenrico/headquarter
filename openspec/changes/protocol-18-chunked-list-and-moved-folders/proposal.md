# Proposal: Protocol 18 chunked session listing, moved-folder recovery, and agent launch args

## Why

1. `Request::List` currently serializes every session in one `Response::Sessions` frame capped by `MAX_PAYLOAD = 1 MiB`, which causes the socket/remote stream to fail once an owner's catalog exceeds ~1,700 sessions (and repeats empty/default fields on every `SessionInfo`).
2. Sessions whose project folder was moved or renamed are silently hidden in Open Sessions and cannot be relocated in Headquarter; remote clients also have no way to know whether a session's folder still exists on the host.
3. Codex (and other agents) restarted after a host restart lose default runtime flags unless configurable per agent in `config.toml`.

## What changes

- Bump `PROTOCOL_VERSION` to `18`, compact `SessionInfo` JSON with `skip_serializing_if` defaults, add host-computed `folder_exists: bool` on `SessionInfo`, add `cwd: Option<String>` on `Request::Resume`, and add `Response::SessionsChunk` so large session lists stream cleanly below `MAX_PAYLOAD` across local, desktop remote, CLI, and Android (`hq-mobile`) clients.
- Add `Store::update_cwd` and moved-folder relocation on `Resume { cwd: Some(...) }` for Codex and Antigravity (`agy`), while refusing with a clear path-locked explanation for Claude Code without modifying `~/.claude`.
- Add `[agents.<id>] extra_args = [...]` in `hq-config` applied on session spawn and restart.
- Add an opt-in "Show moved folders" toggle in Open Sessions, host-driven folder-missing detection and "Locate folder…" recovery in the desktop inactive pane, and `--cwd` on `hq resume`.
