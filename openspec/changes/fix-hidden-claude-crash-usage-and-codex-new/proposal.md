# Fix hidden Claude crash strikes, startup usage PATH race, and Codex /new rollout rebinding

Status: approved by the owner on 2026-12-04 (`research/notes/2026-12-04-roadmap-plan.md`, Phase 0).

## Why

Three daemon bugs affect daily reliability:
1. Hidden Claude Code probes (`claude_usage.rs`, `agent_check.rs`, and `reap_child` in `host/mod.rs`) call `portable_pty::Child::kill()`, which sends `SIGKILL` after 200 ms, making `EXIT_WAIT` dead code. Claude Code never clears its fullscreen boot canary (two strikes disable fullscreen globally in `~/.claude.json`), and `agy` leaves crash logs.
2. `Host::usage(true)` spawns background Codex/Claude reads immediately on subscribe without waiting for `login_path_settled`, unlike `usage_loop()`.
3. After running `/new` inside a hosted Codex session, `Hosted::conversation_known` never refreshes and `DetailsBook::rollouts` keys only by session id, pinning `agent_session_id`, header details, subagent cleanup, and later `Resume` to the old pre-`/new` rollout.

## What Changes

- Add `hq_signals::external::hangup(pid)` sending `SIGHUP` explicitly without `portable-pty`'s 200 ms `SIGKILL`, and use it in `claude_usage::reap_child`, `agent_check::reports_at_start`, and `host::reap_child` so `EXIT_WAIT` runs before `force_kill`.
- Pass `CLAUDE_CODE_NO_FLICKER=0` on hidden Claude Code probe launches (`claude_usage` and `agent_check`).
- Guard subscribed background refreshes in `Host::usage(true)` behind `self.login_path_settled`.
- Re-check Codex rollouts when a hosted Codex turn finishes (`Working -> DoneUnread | Done`) without stealing a rollout owned by another live session, and key `DetailsBook::rollouts` by `(conversation_id, CodexRollout)` so header details follow the new rollout immediately.

## Non-goals

- Protocol changes (stays on Protocol 17).
- Changes to Claude Code or Codex configuration files.

## Capabilities

No new capabilities added (`database`, `deployed` unchanged).
