# Proposal: Central Provider Descriptor Registry

## Why

Provider metadata and dispatch rules (`id`, `binary`, display/short names, `launch_spec`, `close_keys`, hook/OSC-7501/session-id/folder-lock capabilities, and conversation removal support) are currently duplicated across `match agent` blocks in `hq-signals`, `hq-protocol`, and downstream crates. Adding upcoming providers (`pi`, `opencode`, `goose`, once locally installed and evidenced) becomes repetitive and error-prone without a single authoritative descriptor table.

## What changes

- Add `hq_signals::provider` defining `ProviderSpec`, `ProviderCapabilities`, `QuotaMechanism`, `RemovalCapability`, and the static `PROVIDERS` table, exposed via `Agent::spec(self)` and `provider::by_id(id)`.
- Route `Agent::id`, `Agent::binary`, `Agent::display_name`, `Agent::short_name`, `Agent::capabilities`, `adapters::launch_spec`, `adapters::close_keys`, `hq_protocol::notifications::agent_name`, and `hq_protocol::removal_ways` through `Agent::spec()`.
- Preserve 100% identical runtime behavior for `claude`, `codex`, and `agy`; no new providers are enabled until locally installed and backed by real CLI evidence in `research/evidence/`.
