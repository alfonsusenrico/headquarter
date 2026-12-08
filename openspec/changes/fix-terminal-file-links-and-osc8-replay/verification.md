# Verification: Local file links and OSC 8 catch-up replay

Date: 2026-12-08
Branch: `fix/terminal-file-links-and-osc8-replay` (base `main` `621da97`)

## Commands and results

- `cargo fmt --all --check`: **passed**
- `cargo clippy --workspace --all-targets --locked -- -D warnings`: **passed** (0 warnings)
- `cargo deny --locked check`: **passed** (`advisories ok, bans ok, licenses ok, sources ok`)
- `cargo test --locked -p hq-links`: **passed** (9 passed, 0 failed — includes `local_policy_matches_osc8_and_plain_file_links_and_rejects_remote_hosts`, `parse_file_uri_handles_percent_encoding_fragments_and_local_hostnames`, `resolve_local_file_opens_safe_files_and_reveals_apps_binaries_and_symlinks`, `web_only_policy_rejects_file_and_ftp_links`)
- `cargo test --locked -p hq-daemon --lib snapshot::tests`: **passed** (9 passed, 0 failed — includes `osc8_hyperlinks_round_trip_across_rows_and_close_cleanly`)
- `cargo test --locked -p hq-app`: **passed** (236 passed, 0 failed, 1 pre-existing ignored — includes `link_preview_pill_keeps_aa_contrast_in_built_in_themes` and `every_program_the_app_starts_goes_through_quiet`)
- `cargo test --locked -p hq-mobile`: **passed** (39 passed, 0 failed — confirms phone keeps `WebOnly` link behavior)
- `cargo test --locked -p hq-cli --test catchup`: **passed** (2 passed, 0 failed — includes `osc8_file_hyperlinks_survive_session_reattach`)
- `openspec validate fix-terminal-file-links-and-osc8-replay --type change --strict`: **passed**
- GitHub Actions (`linux` and `windows` PR checks): verified on PR after push.

## Acceptance coverage

- Local OSC 8 and plain-text `file:` URIs (`file:///...`, `file://localhost/...`, `file://<local_host>/...`, relative `file:...`, percent-encoded spaces, unencoded `%`, `#L10-L20`, `:10:5`): covered by `hq-links` unit tests.
- Executable/bundle/installer/symlink reveal-instead-of-execute: covered by `resolve_local_file_opens_safe_files_and_reveals_apps_binaries_and_symlinks` (`.app`, `.app/`, symlink to `.app`, extensionless `+x`, ELF binary) and wired to `/usr/bin/open -R`, `xdg-open <parent>`, and `explorer.exe /select, <path>`.
- Remote sessions and phone stay `WebOnly`: covered by `web_only_policy_rejects_file_and_ftp_links` and `hq-mobile` tests.
- Hovered link preview pill WCAG 2.2 AA contrast (>= 4.5:1): covered by `link_preview_pill_keeps_aa_contrast_in_built_in_themes`.
- OSC 8 preservation across session reattach catch-up: covered by `osc8_hyperlinks_round_trip_across_rows_and_close_cleanly` and `osc8_file_hyperlinks_survive_session_reattach`.
