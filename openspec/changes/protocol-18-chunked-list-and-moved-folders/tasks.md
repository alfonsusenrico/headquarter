# Tasks

Status: approved by owner on 2026-12-04.

- [x] 1.1 Update `hq-protocol` to Protocol 18: compact `SessionInfo` serialization, `folder_exists: bool`, `Request::Resume.cwd`, and `Response::SessionsChunk`, with wire round-trip and compaction unit tests.
- [x] 1.2 Add `Store::update_cwd` in `hq-store` and `[agents.<id>] extra_args` in `hq-config` with unit tests.
- [x] 1.3 Update `hq-daemon` to populate `folder_exists`, stream chunked `List` above threshold, relocate `codex`/`agy` (and explain path-locked `claude`) on `Resume { cwd }`, and apply configured `extra_args`.
- [x] 1.4 Update `hq-client`, `hq-cli`, `hq-mobile`, and `hq-remote` example to handle `SessionsChunk`, add `hq_client::resume_in_folder` and `hq resume --cwd`.
- [x] 1.5 Update desktop `OpenSessions` ("Show moved folders" toggle + "Moved" badge) and `Workspace` inactive pane (`!session.folder_exists` + "Locate folder…" picker + Claude path-locked note).
- [x] 1.6 Add 5,000-session chunked `List` integration test, moved-folder resume tests, and `extra_args` test; run full verification (`./scripts/check`, Android core/Gradle if needed, strict OpenSpec validation) and record in `verification.md`.
