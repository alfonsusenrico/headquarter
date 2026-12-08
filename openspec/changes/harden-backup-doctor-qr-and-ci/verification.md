# Verification

Verified on branch `fix/backup-security-doctor-and-qr-ci`:

- `cargo fmt --all -- --check`: passed
- `cargo clippy --workspace --all-targets --locked -- -D warnings`: passed
- `cargo test --locked -p hq-store -p hq-cli --lib`: 22 + 21 passed
- `cargo test --locked -p hq-cli --test backup`: 6 passed (symlink escape rejected under `--dry-run`, un-manifested `state.db` rejected, `remote_devices` cleared when importing without `--include-keys`, `--force` protects existing `config.toml`, `themes/` dir entry accepted, `hq doctor` fails on invalid `config.toml`)
- `python3 scripts/provider-watch --self-test`: ok (3 providers, schema v1)
- `openspec validate --all --strict`: 30/30 passed
