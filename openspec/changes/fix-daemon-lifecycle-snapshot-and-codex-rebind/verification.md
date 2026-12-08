# Verification

Verified on branch `fix/daemon-lifecycle-snapshot-and-codex-rebind`:

- `cargo fmt --all -- --check`: passed
- `cargo clippy --workspace --all-targets --locked -- -D warnings`: passed
- `cargo test --locked -p hq-protocol -p hq-daemon --lib`: 48 daemon + all protocol unit tests passed
- `cargo test --locked -p hq-signals --lib`: 131 + 2 (`forward::tests`) passed
- `cargo test --locked -p hq-cli --test catchup --test protocol18 --test host`: 1 + 2 + 92 passed
- `openspec validate --all --strict`: 30/30 passed
