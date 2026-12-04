# Design

Approved by owner on 2026-12-04 (`D3.1` Usage footer + calm dot, `D3.3` warn active sessions and allow).

## Decisions

1. **Local-only by construction (Protocol 17)**: The interactive update PTY is spawned inside `hq-app` via `portable-pty` only on `cfg(not(windows))` and only when inspecting the local host. Remote clients and Windows show the detected command with Copy-only guidance, eliminating any remote command-execution surface without needing a protocol bump.
2. **Install method detection (`crates/hq-discovery/src/update.rs`)**:
   - Settings-pinned binaries (`Source::Settings`) become `PinnedOrCustom` with an explicit note.
   - Symlinks into Homebrew `Caskroom` -> `brew upgrade --cask <cask>`; `Cellar` / Homebrew prefix -> `brew upgrade <formula>`.
   - Paths under `.nvm/`, `.volta/`, `.bun/`, `pnpm`, `.local/share/mise/`, `.asdf/`, or `.npm-global/` -> `NodeManager` (no `sudo`).
   - Paths inside system `node_modules` check writeability of the `node_modules` directory: writable runs `npm install -g <pkg>@latest`, non-writable prefixes `sudo`.
   - Native binaries for `claude` or `agy` use `<bin> update`.
   - Multiple distinct binaries found on `PATH` emit a shadowed-install warning.
3. **Privacy and safety**: No PTY output, keystrokes, or `sudo` passwords are written to disk or logs. Post-update verification calls the existing local-only `Request::CheckAgents {}` to verify OSC 7501 status and usage reading without spending tokens.
