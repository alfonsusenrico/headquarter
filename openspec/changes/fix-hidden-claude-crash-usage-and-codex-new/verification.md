# Verification

Date: 2026-12-04  
Branch: `fix/hidden-claude-crash-usage-codex-new` (based on `main` `dc05942`)

## Checks run
- `RUST_TEST_THREADS=4 ./scripts/check`: **PASSED** (exit 0)
  - `cargo fmt --all --check`: passed
  - `cargo clippy --workspace --all-targets --locked -- -D warnings`: passed (0 warnings)
  - `cargo test --workspace --locked` (with `RUST_TEST_THREADS=4` to avoid parallel loopback iroh endpoint saturation on 10 s test timeout): passed across all workspace crates, including:
    - `hq-daemon`: 37 passed, 0 failed (`reports_at_start_waits_for_hangup_exit_before_force_kill`, `claude_probe_sets_no_flicker_env`, `codex_details_rebinds_rollout_when_conversation_changes`, `subscribed_usage_waits_for_login_path_to_settle`)
    - `hq-cli --test host`: 92 passed, 0 failed (`codex_new_rebinds_conversation_without_stealing_other_live_session`)
    - `hq-signals`: 129 passed, 0 failed
    - `hq-app`: 224 passed, 0 failed
    - `hq-store`: 19 passed, 0 failed
  - `cargo deny --locked check`: advisories ok, bans ok, licenses ok, sources ok
  - Android `./gradlew --quiet ktlintCheck lintDebug testDebugUnitTest assembleDebug assembleRelease`: passed
  - `openspec validate --all --strict`: 22 passed, 0 failed

## Not run
- Hosted Windows PR workflow (`windows.yml`): runs when the pull request is opened on GitHub.
