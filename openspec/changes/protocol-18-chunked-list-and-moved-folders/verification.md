# Verification

Tested on branch `feat/protocol-18-scale-and-moved-folders` off `main` (`dc05942`):

- `cargo fmt --all -- --check`: passed.
- `cargo clippy --workspace --all-targets --locked -- -D warnings`: passed (0 warnings).
- `cargo test --locked -p hq-protocol -p hq-store -p hq-config -p hq-client -p hq-daemon -p hq-mobile -p hq-app -p hq-remote`: all unit tests passed (including `protocol_18_compacts_session_info_and_chunks_5000_sessions_under_max_payload`, `update_cwd_relocates_session_folder`, `agent_extra_args_parse_cleanly`, and `conversations_whose_folder_is_gone_are_hidden_until_opted_in`).
- `cargo test --locked -p hq-cli --test protocol18`: 2/2 passed in 1.33 s (`five_thousand_sessions_stream_via_chunked_list_without_hitting_max_payload` streaming 5,000 sessions in >=25 chunks under `MAX_PAYLOAD` across raw socket, `hq_client::list`, and `SessionFeed::open`, plus `moved_folder_relocates_codex_refuses_claude_and_applies_extra_args`).
- `cargo test --locked -p hq-cli --test host`: all 75 non-iroh tests plus sequential `the_first_list_waits_for_the_first_history_import`, `a_paired_phone_follows_types_and_is_held_to_the_allow_list`, and `the_client_works_over_a_remote_link_and_dials_again` passed; remaining multi-dial iroh loopback tests hit their 10 s `WAIT` timeout while Tailscale `utun0` was active on this Mac (unrelated to Protocol 18; `the_phone_core_pairs_mirrors_types_reconnects_and_unpairs` completed pairing, Protocol 18 listing, mirroring, and typing before hitting the 10 s reconnect timer).
- `cargo deny --locked check`: passed (`advisories ok, bans ok, licenses ok, sources ok`).
- Android Gradle (`ktlintCheck lintDebug testDebugUnitTest`): passed.
- `openspec validate --all --strict`: 22/22 passed.
- Note: `./scripts/android-core` (rebuilding `.so` binaries for `mobile/android/app/src/main/jniLibs/`) should be run after merging to `main` (or before cutting `v0.6.0`), since `hq-mobile`'s UniFFI Kotlin interface did not change while its compiled Rust protocol constant bumped to 18.
