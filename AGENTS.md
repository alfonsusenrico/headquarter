# Headquarter

<!-- pakem:profile name=personal version=1.0.1 sha256=1c6beb9c1bcc7e2717cc2783f1aa19692ba35b99ba577fdb9e0b548ddbd4bf22 -->
Personal project rules (Pakem profile `personal`):

- Prefer free services and tiers, weighed against quality (`default:free-first`). When
  a paid option is clearly better, propose it with the free alternative, a monthly
  cost estimate, and the quality gained. Record an approved one as an `## Overrides`
  bullet naming the service and its budget.
- Call models through the owner's AI inference gateway. A project with only a simple
  AI call may call a provider directly and says so in `AGENTS.md`.
- Repositories live on GitHub, private unless the owner makes one public. Checks run on
  GitHub-hosted runners in public repositories and on the owner's self-hosted runner in
  private ones.
- Hosts and environments are chosen per project (`deploy/release.toml`), and services
  release with `pakem release`. Runtime settings and secrets live in env files on the
  host, never in the repository.
- Code, docs, and commits are in English; each project states the language of its UI
  and generated content.
- Commit with the owner's own name and personal email, set repo-locally before the
  first commit. The owner reviews and merges.
<!-- /pakem:profile -->

## Purpose and boundaries

Headquarter (`headquarter`, alias `hq`) is the owner's desktop terminal for coding-agent
CLIs (Claude Code, Codex, Antigravity `agy`, and others it discovers). It hosts sessions,
organizes them in sidebar groups, tracks status (working, needs you, unread, idle, inactive),
and shows provider usage. Targets macOS and Linux; Windows runs as a remote client only.

- **Owns:** launched PTYs, injected per-launch hooks, session index, groups, unread flags, and quota snapshots.
- **Observes only:** external sessions (never attaches, signals, or writes to outside processes).
- **Never:** edits agent home config (`.claude`, `.codex`, `.gemini`), passing integration per launch (`--settings`, env), or persists prompt text or model output (index keeps metadata only).
- **Removal exception (owner, 2026-10-23):** removing a past conversation in Add sessions sends Claude's transcript and sibling folder to Trash, uses Codex's own `archive`/`delete`, and never touches `agy` (`host/remove.rs`).
- **Sent images (2026-11-06) and files (2026-12-30):** stored owner-only in `images/` and `files/<session id>/`, deleted after 7 days or with the session (`host/uploads.rs`).

Capabilities: database, deployed
Design surface: desktop application (session sidebar, terminal pane, quota footer, and an
office view over the pane), and a phone app (Android: home mirroring the sidebar, session terminal with a key row, pairing, settings)
Delivery: us
Language: UI text English; relative ages as `0m`, `1m`, `3h`, `2d`, `5w` (no seconds); times in local 12-hour format.

## Commands

```bash
./scripts/check     # the project's CI, before every push: fmt, clippy -D warnings, tests, cargo-deny, OpenSpec
HQ_DATA_DIR=/tmp/hq-dev cargo run -p hq-cli --bin hq -- new claude   # the CLI, isolated data folder
./scripts/android-core                            # the phone's Rust core and Kotlin binding
(cd mobile/android && ./gradlew assembleDebug)    # the Android app (JDK 17, Android SDK and NDK)
cargo run -p hq-app --bin headquarter-app -- --quit-after 5   # open the app, quit after 5 s
```

Isolate runs with real agents through `HQ_DATA_DIR` and `HQ_CONFIG_DIR`, never
`XDG_DATA_HOME`: agents inherit it, and Claude Code then reinstalls itself under it and repoints
its launcher. Tests isolate the rest in `TestEnv` (`crates/hq-cli/tests/host.rs`), never use
what the machine has installed, and write a program they run with `hq_test_support::write_program`.

## Architecture map

Each crate and folder: [`docs/architecture.md`](docs/architecture.md).

- `openspec/` is the source of truth for behaviour; its archive, `research/` and the
  `docs/ref *.jpg` references stay local (`.gitignore`).

## Project rules

- Titles read from agent history are display-only: never write them to the index, the
  log, or evidence files (owner decision 2026-10-20).
- Status comes first from OSC 7501, which Claude Code, Codex, and agy all emit once the
  terminal answers its query. Hooks supplement it for Claude (session id, tools,
  reasons). Output activity is a fallback until the first structured report.
- Agent CLI formats (transcripts, rollout files, hook payloads) are unstable contracts: parse
  defensively, tolerate unknown fields, record observed versions in `research/evidence/`.
- Licence hygiene: no code from AGPL or GPL projects (Warp, Zed's `terminal` crate, cmux);
  ideas and wire formats only. Dependencies are MIT, Apache-2.0 or similarly permissive.
- Remote access: a paired phone or desktop reaches only what `allowed()` in `host/remote.rs`
  lists for its kind (an exhaustive match: each new request is decided there). The host key
  (`remote.key`, mode 600), pairing secrets, typed input and terminal output never reach logs.
  Relays default to n0's public ones; a personal relay is a setting, never the default (owner,
  2026-10-26).
- Each theme is designed for its own background (UI and UX rule): the chrome in `theme.rs`,
  themes made in the creator, the agents' marks, the phone's two themes, and what agents draw
  in the terminal (owner, 2026-10-28).
- The phone app keeps no session content: only its key (Keystore-wrapped, backups off), the
  paired computers' names, keys and relays, and its settings. Its logs carry connection
  events and link timings only. Kotlin formats with ktlint, and Android Lint runs with warnings as errors.
- GPUI comes from the `gpui-pre` snapshot crates, pinned with `=`; upgrade them together and
  re-run the app. `gpui-pre-macos` is patched in `vendor/` (see its `README-HEADQUARTER.md`).

## Capability standards

Where a standard differs from defaults:

- `database`: bundled SQLite (`rusqlite`), not PostgreSQL (single-user local index); tests run real SQLite; startup migrations run under the single-instance lock with checksum verification.
- `deployed`: desktop app serving no HTTP requests (event logs only); rollback fixes forward (`## Release`).
- Checks: `./scripts/check` runs locally before every push (owner, 2026-10-21). Hosted PR checks: `linux.yml` (workspace on Ubuntu), `windows.yml` (client crates on Windows), and `release.yml` (`dist` on tags). Not covered: secret history scan (review diffs for secrets).
- Dependencies: `deny.toml` checks `unmaintained` for workspace direct dependencies only, because GPUI's tree carries unmaintained transitive crates (2026-10-20).

## Release

Full checklist, verification steps, and APK signing details: [`docs/release.md`](docs/release.md).

- Who: the agent on the owner's go; versions `vMAJOR.MINOR.PATCH` shared across all crates and the APK.
- Flow: `chore/release-X.Y.Z` PR (bump crates, `Cargo.lock`, `CHANGELOG.md`, `./scripts/check` green) -> owner merges -> tag `vX.Y.Z` on `main` -> push tag -> watch `release.yml` (`dist`, Android APK, Windows setup) -> verify assets, checksums, `apksigner` cert, and `hq --version`.
- After (owner, 2026-11-16): remove debug builds/pairings, sandbox hosts/folders, downloads, and scratch files with codes or captures; keep `research/evidence/`.
- Rollback: never move or reuse a tag; fix forward. Marking a release as pre-release needs the owner.

## References

- Claude Code hooks: https://code.claude.com/docs/en/hooks
- Codex app-server: https://learn.chatgpt.com/docs/app-server
- Antigravity CLI hooks: https://antigravity.google/docs/hooks
