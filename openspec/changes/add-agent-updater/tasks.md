# Tasks

Status: approved by owner on 2026-12-04 (`D3.1`, `D3.3`).

- [x] 1.1 Implement `hq_discovery::update` (`InstallMethod`, `UpdatePlan`, `plan_update`, semver comparison, upstream package metadata) with comprehensive unit tests in `crates/hq-discovery/src/update.rs`.
- [x] 1.2 Add non-blocking daily cached upstream lookup (`crates/hq-app/src/agent_updates.rs`) and `portable-pty` non-Windows dependency in `crates/hq-app/Cargo.toml`.
- [x] 1.3 Implement `AgentUpdateModal` (`crates/hq-app/src/modal/agent_update.rs`) with active-session warning (`D3.3`), Copy button, ephemeral interactive local PTY runner, and post-update `CheckAgents` verification.
- [x] 1.4 Wire calm update dot and `Update…` action into the Usage footer/popover in `crates/hq-app/src/workspace.rs` (`D3.1`, zero sidebar banners).
- [x] 1.5 Verify fmt, clippy, unit tests, `cargo-deny`, and strict OpenSpec validation, recording results in `verification.md`.
