# Design

Approved by owner on 2026-12-04 (Phase 5A of the roadmap plan; `D5.1` Registry first before Pi/OpenCode/Goose).

## Structure

`crates/hq-signals/src/provider.rs` holds one immutable `ProviderSpec` entry per `Agent` variant inside `PROVIDERS: [ProviderSpec; 3]`:
- Identity: `agent`, `id`, `display_name`, `short_name`, `binary`.
- Lifecycle: `launch: fn(&LaunchContext<'_>, &OwnerSettings) -> LaunchSpec`, `close_keys: CloseKeys`.
- Capabilities: `osc_7501`, `hooks`, `chosen_session_id`, `folder_locked_history`, `quota: QuotaMechanism`, `removal: &'static [RemovalCapability]`.

Unit tests enforce that `PROVIDERS` matches `Agent::ALL` 1-to-1 with unique ids, non-empty names and exit sequences, and identical behavior to prior per-crate matches.
