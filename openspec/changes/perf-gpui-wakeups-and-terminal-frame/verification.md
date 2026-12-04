# Verification

Tested on branch `perf/gpui-wakeups-and-terminal-frame` off `main` (`dc05942`):

- `cargo fmt --all -- --check`: passed.
- `cargo clippy --workspace --all-targets --locked -- -D warnings`: passed (0 warnings).
- `cargo test --locked -p hq-app`: 226 passed, 0 failed, 1 ignored (including `next_age_rollover_tracks_exact_bucket_boundaries`, `cursor_only_matches_full_build`, and `row_signature_detects_text_style_and_cursor_changes`).
- `openspec validate --all --strict`: 22/22 passed.
