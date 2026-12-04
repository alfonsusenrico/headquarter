# Verification

Tested on branch `refactor/provider-registry` off `main` (`dc05942`):

- `cargo fmt --all -- --check`: passed.
- `cargo clippy --workspace --all-targets --locked -- -D warnings`: passed (0 warnings).
- `cargo test --locked -p hq-signals --lib`: 131/131 passed (including `registry_covers_every_agent_uniquely_and_consistently` and `provider_capabilities_preserve_existing_contracts`).
- `cargo test --locked -p hq-protocol -p hq-daemon -p hq-mobile -p hq-app -p hq-cli --lib`: all passed (`hq-app` 223 passed, 1 ignored; `hq-daemon` 33/33; `hq-cli` 18/18).
- `openspec validate --all --strict`: 22/22 passed.
