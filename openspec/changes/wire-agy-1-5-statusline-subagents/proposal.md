# Proposal: Wire agy 1.5 statusLine subagents, details, and faster usage

## Why

Antigravity CLI (`agy 1.5.26`) added per-session `--settings` with `statusLine` support (including `stack_with_default: true`) and a dedicated `agy usage --json` subcommand (~3.7 s vs ~8 s for `agy -p /usage --output-format json`). Until now, Headquarter launched `agy` without status-line instrumentation, so `agy` sessions showed no model, context meter, or cost in the pane header, did not report running subagents or background tasks (`task_count`) into Headquarter's background work summary, bound conversation IDs only by polling `conversation_summaries.db`, and polled usage slowly.

## What Changes

- Inject per-session `--settings` `statusLine` for hosted `agy` launches via `hq hook-statusline --agent agy --socket <sock>`, preserving `stack_with_default: true` when the owner has no custom `agy` statusLine and chaining the owner's configured `statusLine` (read-only from `.agents/settings.json` / `~/.gemini/antigravity-cli/settings.json`) when enabled.
- Parse sanitized telemetry (`AgyStatusReport`) in `hq-signals` and re-validate on the host: header details (ignoring `context_window_size == 0` during startup), non-empty `conversation_id`, running `subagents` count and newest role/name, asynchronous `task_count`, live `quota` windows (dropping epoch-0 reset sentinels), and `plan_tier`. Privacy-bearing fields (`email`, `conversation_title`, `transcript_path`) are dropped unread.
- Prefer `agy usage --json` in `quota::read_agy`, falling back to `agy -p /usage --output-format json` on older `agy` builds.
- Update `docs/provider-contracts.json` baseline versions (`claude 2.1.339`, `codex 0.174.0`, `agy 1.5.26`) and `agy` flags/usage source.
