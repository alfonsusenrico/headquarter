# Design

## D1. Graceful SIGHUP teardown and `CLAUDE_CODE_NO_FLICKER=0`
- `hq_signals::external::hangup(pid)` sends `sysinfo::Signal::Hangup` so hidden probe children get the full `EXIT_WAIT` (2 s in `claude_usage` and `host::reap_child`, 5 s in `agent_check`) before falling back to `external::force_kill(pid)`.
- Hidden Claude launches set `CLAUDE_CODE_NO_FLICKER=0` so Claude never enters its fullscreen canary boot path during background probes.

## D2. `Host::usage(true)` respects `login_path_settled`
- When `subscribed == true` and `!self.login_path_settled.load(Ordering::SeqCst)`, `Host::usage()` returns the cached disk snapshot immediately without spawning `codex` or `claude`. `usage_loop()` triggers the fresh read as soon as `capture_login_path` sets `login_path_settled = true`.

## D3. Codex `/new` rollout rebinding
- On every `Working -> DoneUnread | Done` transition for a hosted session:
  - First-turn discovery runs even when focused (`Working -> Done`).
  - For `Agent::Codex`, `refresh_codex_conversation` queries `external::codex_conversation(&hosted.cwd, started_secs)`. If a newer conversation id differs from the session's current `agent_session_id` and is not already held by another live hosted session, the host calls `record_conversation`, marks `conversation_known = true`, and pushes updated details via `send_details`.
- `DetailsBook::rollouts` stores `(String, CodexRollout)` (conversation id + handle) and reopens the rollout whenever `conversation` changes or clears.
