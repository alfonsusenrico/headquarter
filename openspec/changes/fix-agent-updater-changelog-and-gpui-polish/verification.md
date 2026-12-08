# Verification

Verified on branch `fix/agent-updater-changelog-and-gpui-polish`:

- `cargo fmt --all -- --check`: passed
- `cargo clippy --workspace --all-targets --locked -- -D warnings`: passed
- `cargo test --locked -p hq-discovery -p hq-app`: 27 + 234 passed (1 ignored)
- `openspec validate --all --strict`: 30/30 passed
