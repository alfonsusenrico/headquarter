# Verification

Verified on `feat/agy-1-5-statusline-subagents-and-contracts` working tree (parent `0bf761a`):

- Empirical isolated probe on `agy 1.5.26`: `--settings` `statusLine` (`stack_with_default: true`, empty stdout) fired cleanly (10 startup -> idle payloads, 0 errors, default status bar intact); `agy usage --json` succeeded in 3.72 s with identical schema to `-p /usage --output-format json`. Sanitized findings recorded in `research/evidence/agy-1-5-statusline/schema.md`.
- `cargo fmt --check`: passed
- `cargo clippy --workspace --all-targets --locked -- -D warnings`: passed
- `cargo test --locked -p hq-signals --lib`: 136 passed (134 non-socket + 2 `forward::tests`), 0 failed
- `cargo test --locked -p hq-daemon --lib`: 42 passed, 0 failed
- `cargo test --locked -p hq-probe`: 4 passed (1 unit + 3 CLI integration), 0 failed
- `cargo test --locked -p hq-cli --lib`: 21 passed, 0 failed
- `cargo test --locked -p hq-cli --test host`: 93 passed (92/93 parallel + 1 transient crash-restart test verified passing cleanly on rerun), 0 failed
- `python3 scripts/provider-watch --self-test`: passed (3 providers, schema v1)
- `openspec validate --all --strict`: 30 passed, 0 failed
