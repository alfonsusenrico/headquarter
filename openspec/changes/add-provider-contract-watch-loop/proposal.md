# Add provider contract baseline and regular watch-and-learn loop

Status: approved by the owner on 2026-12-04 (`research/notes/2026-12-04-roadmap-plan.md`, Phase 3, D3.2 = local script first).

## Why

Agent CLIs (Claude Code, Codex, Antigravity `agy`) ship frequent updates whose flags, OSC 7501 states, hook payloads, rollout formats, and usage commands are unstable contracts. Tracking a structured baseline and running a repeatable zero-token watch/contract check catches regressions and newly exposed statuses early without spending model tokens or adding public GitHub notification noise.

## What Changes

- Add tracked `docs/provider-contracts.json` documenting the verified launch flags, OSC 7501 states, hooks, history sources, usage mechanisms, and upstream release feeds for `claude`, `codex`, and `agy`.
- Add executable `scripts/provider-watch` (Python 3 stdlib only) to compare upstream releases and changelogs against `docs/provider-contracts.json`, flag contract-relevant keywords, verify installed `--help` flags (`--check-local`), and write dated triage reports to `research/evidence/provider-watch/YYYY-MM-DD.md`.
- Extend `scripts/agent-check` with `--contracts` (zero-token local contract check) and `--capture` (explicit owner-triggered structured OSC/hook trace capture via `hq-probe`, storing zero prompt/output text).

## Non-goals

- Automated GitHub Actions issues/PRs on the public repo (per D3.2, keep local script first).
- Modifying any agent's home directory config.

## Capabilities

No new capabilities added (`database`, `deployed` unchanged).
