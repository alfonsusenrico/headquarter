# Tasks: Local file links and OSC 8 catch-up replay

## Phase 1: Snapshot OSC 8 preservation (`hq-daemon`)

- [x] Emit OSC 8 open/close sequences in `TerminalBuffer::snapshot()` with control-character sanitization and treat linked cells as non-blank in `row_content_len`.
  - Evidence: `cargo test --locked -p hq-daemon --lib snapshot::tests` (`osc8_hyperlinks_round_trip_across_rows_and_close_cleanly`).
- Expected Result: Reattaching to a session after catch-up replay preserves every valid OSC 8 hyperlink across rows and wraps without bleeding past link boundaries.

## Phase 2: Local `file:` parsing and safety classification (`hq-links`)

- [x] Add `LinkPolicy`, `LinkFinder::at_with`, `parse_file_uri`, `resolve_local_file`, `display_preview`, and reveal-vs-open safety rules (bundles, installers, binaries, extensionless `+x`, symlinks, fragments, `:line:col`, local hostnames).
  - Evidence: `cargo test --locked -p hq-links`.
- Expected Result: Local policy recognizes OSC 8 and plain `file://` URIs for this host, opens regular files/folders, classifies launchers/binaries/symlinks as `FileAction::Reveal`, and rejects remote hosts and `WebOnly` callers.

## Phase 3: Desktop click handling and hover preview (`hq-app`)

- [x] Wire `LinkPolicy` in `TerminalView`, run `resolve_local_file` and platform open/reveal launchers via `process::quiet` off the UI thread, show toast notes for reveals and errors, and render an AA-contrast hovered-link preview pill.
  - Evidence: `cargo test --locked -p hq-app` (`link_preview_pill_keeps_aa_contrast_in_built_in_themes`, `every_program_the_app_starts_goes_through_quiet`), `cargo clippy --workspace --all-targets --locked -- -D warnings`.
- Expected Result: Local desktop sessions open regular `file:` links, reveal executables in Finder/Explorer/file manager, display an AA-contrast preview pill on hover, and remote desktop sessions keep `WebOnly`.

## Phase 4: Verification and PR delivery

- [x] Run fmt, clippy, unit and catchup tests, and `openspec validate --all --strict`, record results in `verification.md`, push `fix/terminal-file-links-and-osc8-replay`, open a PR against `main`, and verify GitHub CI (`linux` and `windows`) passes.
  - Evidence: CI run URLs and verification record in `verification.md`.
- Expected Result: Clean PR ready for owner review and merge before updating `v0.7.0` PR #178.
