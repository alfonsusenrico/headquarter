# Tasks

Status: approved by owner on 2026-12-04 (`D5.1`).

- [x] 1.1 Create `crates/hq-signals/src/provider.rs` with `ProviderSpec`, `ProviderCapabilities`, `QuotaMechanism`, `RemovalCapability`, `PROVIDERS`, `by_id`, and invariant unit tests.
- [x] 1.2 Route `Agent` methods, `adapters::launch_spec`, `adapters::close_keys`, `hq_protocol::notifications::agent_name`, and `hq_protocol::removal_ways` through `Agent::spec()`.
- [x] 1.3 Verify fmt, workspace clippy, workspace unit tests, and strict OpenSpec validation, recording results in `verification.md`.
