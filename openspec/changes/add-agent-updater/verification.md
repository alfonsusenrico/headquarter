# Verification

Tested on branch `feat/agent-updater` off `main` (`dc05942`):

- `cargo fmt --all -- --check`: passed.
- `cargo clippy --workspace --all-targets --locked -- -D warnings`: passed (0 warnings).
- `cargo test --locked -p hq-discovery`: 25/25 passed (including Homebrew formula/cask, global npm sudo/non-sudo, nvm/node-manager, native CLI, shadowed PATH installs, settings-pinned fallback, and semver comparison).
- `cargo test --locked -p hq-app`: 225 passed, 0 failed, 1 ignored (including `active_session_counts_separates_live_and_working_for_target_agent`, `version_cache_round_trips`, and `every_program_the_app_starts_goes_through_quiet`).
- `cargo deny --locked check`: passed (`advisories ok, bans ok, licenses ok, sources ok`).
- `openspec validate --all --strict`: 22/22 passed.
