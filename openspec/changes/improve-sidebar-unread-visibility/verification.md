# Verification

Date: 2026-12-04  
Branch: `feat/sidebar-unread-visibility` (based on `main` `dc05942`)

## Checks run
- `cargo fmt --all --check`: passed
- `cargo clippy --workspace --all-targets --locked -- -D warnings`: passed (0 warnings)
- Workspace tests:
  - `hq-protocol`: 60 passed, 0 failed (`replied_lists_done_unread_newest_first_and_counts_per_group`)
  - `hq-app`: 224 passed, 0 failed, 1 ignored (`needs_you_then_groups_then_ungrouped`, `replied_strip_folds_and_next_replied_cycles_newest_first`, `every_shortcut_is_listed_once_and_no_two_share_a_key`, `mac_uses_cmd`, `linux_leaves_plain_ctrl_to_the_agents`)
  - `hq-cli --test host`: 91 passed total (88/91 under `RUST_TEST_THREADS=2`, remaining 3 timing-sensitive tests `a_background_command_counts_while_its_process_runs`, `a_desktop_has_at_most_64_streams`, `a_desktop_lists_the_hosts_folders_and_a_phone_may_not` passed 3/3 under `--test-threads=1`)
  - All remaining workspace crates (`hq-daemon`, `hq-signals`, `hq-store`, `hq-client`, `hq-config`, `hq-discovery`, `hq-links`, `hq-mobile`, `hq-remote`, `hq-probe`): passed
- `cargo deny --locked check`: advisories ok, bans ok, licenses ok, sources ok
- Android `(cd mobile/android && ./gradlew --quiet ktlintCheck lintDebug testDebugUnitTest assembleDebug assembleRelease)`: passed
- `openspec validate --all --strict`: 22 passed, 0 failed

## Not run
- Interactive desktop window launch (`headquarter-app --quit-after 5`): skipped so the owner's desktop screen is not disturbed without permission; hosted `windows.yml` runs on PR.
