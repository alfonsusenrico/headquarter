# Tasks

- [x] Fix `hq-discovery::update` (`rustix` `W_OK`, partial `node_modules`/bin `sudo`, Intel `/usr/local`, `yarn`/`fnm`) + unit tests.
- [x] Fix `hq-app::agent_updates` (zero-idle-polling stat fingerprints, `data_dir()`, `check_updates = false`, partial cache merge) + unit tests.
- [x] Fix `AgentUpdateModal` (Linux `EIO`, focus retention, `LocalPty::drop`, `EntityInputHandler` + paste, direct PATH-preserving execution, scrollback) + unit tests.
- [x] Fix `workspace.rs` & `open_sessions.rs` (hide fallback `"Update CLI…"`, local-host guard + `local_sessions()`, activation/Usage/Refresh silent checks, running-modal guard, local `folder_gone` + `resume_failed`, `window_visible` + `live_reload`).
- [x] Fix "What's new" inline Markdown & preamble paragraphs in `update.rs` and `workspace/update.rs` + unit tests.
- [x] Fix PTY batch yield, 2-cell block cursor, 110 ms macOS display-link idle timeout, and `Pane::Details` header Shell gate.
- [x] Run fmt, clippy, tests (`hq-discovery`, `hq-app`), and `openspec validate --all --strict`.
