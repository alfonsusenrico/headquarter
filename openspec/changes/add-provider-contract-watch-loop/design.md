# Design

## D1. Tracked contract baseline (`docs/provider-contracts.json`)
- Records per provider (`claude`, `codex`, `agy`): `binary`, `npm_package`, `github_repo`, `observed_version`, `required_help_flags`, `osc7501_states`, `hooks`, `usage_source`, and `history_source`.
- Serves both as the baseline for upstream release watch diffs and as the onboarding contract checklist for future providers in Phase 5.

## D2. Local watch and triage script (`scripts/provider-watch`)
- Zero third-party Python dependencies (`urllib.request`, `json`, `subprocess`, `re`).
- Modes:
  - Default: queries npm/GitHub releases (when reachable) + installed local versions, flags changelog entries mentioning `OSC 7501`, `7501`, `hook`, `status`, `session`, `resume`, `usage`, `quota`, `fullscreen`, `no_flicker`, `rollout`, `breaking`, and writes `research/evidence/provider-watch/YYYY-MM-DD.md`.
  - `--check-local`: runs `<binary> --help` for each installed provider and verifies every `required_help_flags` entry is present (exit non-zero on regression).
  - `--offline`: skips network lookups and checks installed versions + `--help` contracts only.
  - `--self-test`: validates `docs/provider-contracts.json` and runs built-in unit tests for triage matching and version comparisons.

## D3. `scripts/agent-check` extensions
- `--contracts`: runs `scripts/provider-watch --check-local` before `hq agents --check` so CLI flag regressions appear in the daily evidence note.
- `--capture`: with `--turn`, saves a sanitized OSC/hook wire trace summary alongside the turn check using `hq-probe` (no prompt/model text written).
