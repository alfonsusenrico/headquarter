# Tasks

Status: approved by owner on 2026-12-04.

- [x] 1.1 Add `external::hangup(pid)` in `hq-signals`, switch hidden probe teardown in `claude_usage.rs`, `agent_check.rs`, and `host/mod.rs` to SIGHUP + `EXIT_WAIT` + `force_kill`, and set `CLAUDE_CODE_NO_FLICKER=0` on hidden Claude probes. Evidence: `reports_at_start_waits_for_hangup_exit_before_force_kill` and `claude_probe_sets_no_flicker_env`.
- [x] 1.2 Guard `Host::usage(true)` background spawns behind `login_path_settled`. Evidence: `subscribed_usage_waits_for_login_path_to_settle`.
- [x] 1.3 Rebind Codex conversation id and `DetailsBook::rollouts` after `/new` without stealing another live session's conversation. Evidence: `codex_details_rebinds_rollout_when_conversation_changes` and `codex_new_rebinds_conversation_without_stealing_other_live_session`.
- [x] 1.4 Run `./scripts/check` and record results in `verification.md`.
