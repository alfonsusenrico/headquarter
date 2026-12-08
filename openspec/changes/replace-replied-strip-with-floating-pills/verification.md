# Verification

Verified on branch `feat/sidebar-floating-replied-and-background-unread`:

- `cargo fmt --all -- --check`: passed
- `cargo clippy --workspace --all-targets --locked -- -D warnings`: passed
- `cargo test --locked -p hq-protocol -p hq-app`: 61 + 231 passed (1 ignored)
- `openspec validate --all --strict`: 30/30 passed
