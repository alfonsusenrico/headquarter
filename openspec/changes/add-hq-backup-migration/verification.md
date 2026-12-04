# Verification

Tested on branch `feat/hq-backup-migration` off `main` (`dc05942`):

- `cargo fmt --all -- --check`: passed.
- `cargo clippy --workspace --all-targets --locked -- -D warnings`: passed (0 warnings).
- `cargo test --locked -p hq-store`: 21/21 passed (including `export_snapshot_and_remap_cwds_preserve_metadata_and_drop_devices_by_default` and `apply_remaps_requires_path_boundary`).
- `cargo test --locked -p hq-cli --lib`: 20/20 passed (including `parse_remaps_validates_old_equals_new` and `archive_member_validation_blocks_traversal_and_unknown_files`).
- `cargo test --locked -p hq-cli --test backup`: 3/3 passed (export/import round-trip with `--remap` and `--dry-run`, `hq doctor` pass, `--include-keys` restoring mode `0600`, non-empty overwrite refusal without `--force`, and tampered archive SHA-256 rejection).
- `cargo deny --locked check`: passed (`advisories ok, bans ok, licenses ok, sources ok`).
- `openspec validate --all --strict`: 22/22 passed.
