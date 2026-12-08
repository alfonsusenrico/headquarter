# Harden backup import, doctor, QR color detection, and CI coverage

Status: approved by the owner on 2026-12-08 (`research/notes/2026-12-08-v060-post-soak-audit.md`, PR 2).

## Why

The post-v0.6.0 audit surfaced four operational and security gaps:
1. `hq backup import` inspected archive member names without rejecting symlinks or special files before extraction, and opened `state.db` even when omitted from `manifest.json` (allowing symlink target writes even under `--dry-run` and bypassing SHA-256 verification). It also skipped the host lock, left orphaned `remote_devices` rows when importing a `--include-keys` archive without `--include-keys`, checked `--force` only on `state.db`, copied `state.db` non-atomically, created staging dirs with default umask, and omitted SQLite `busy_timeout`.
2. `hq doctor` ignored `discovered.settings_error`, ran `--help` without login `PATH` or a timeout, matched flags via substring instead of token boundaries, and omitted `agy`'s `--conversation` flag.
3. `QrColor::detect` emitted ANSI escape sequences under `TERM=dumb` when `COLORTERM` was set, treated empty `NO_COLOR=""` as disabling color, and missed `*-direct` truecolor terminals.
4. `.github/workflows/windows.yml` omitted `hq-discovery` and `hq-signals`, `scripts/provider-watch` used substring flag matching and included draft/prerelease GitHub releases, and `AGENTS.md` did not list `linux.yml` under hosted PR checks.

## What Changes

- Validate `tar -tvzf` entry types before extraction, walk extracted files with `symlink_metadata` (rejecting symlinks, non-regular files, unexpected directories, and un-manifested files), gate `state.db` handling on `manifest.files.contains_key("state.db")`, strip `remote_devices` when `!restore_key`, lock `paths.lock` during import, enforce `--force` across `state.db`/`config.toml`/`themes/*.toml`/`remote.key`, install `state.db` via sibling temp file + atomic rename, enforce `0o700`/`0o600` creation modes, allow `"themes/"` directory entries, and add SQLite `busy_timeout(5s)` + `DELETE` journal mode in `hq-store::backup`.
- Report invalid `config.toml` in `hq doctor`, pass login `PATH` (via `remember_login_path`) + stripped parent markers + 5 s timeout + token-boundary flag matching, and verify `--conversation` for `agy`.
- Fix `QrColor::detect` for `TERM=dumb`, empty `NO_COLOR=""`, and `*-direct`.
- Expand `.github/workflows/windows.yml` to clippy `hq-discovery`/`hq-signals` and test `hq-discovery::update`, harden `scripts/provider-watch` flag matching and release ordering, and list `linux.yml` in `AGENTS.md`.

## Non-goals

- Protocol changes (stays on Protocol 18).
- Changing the backup manifest schema version.

## Capabilities

No new capabilities added (`database`, `deployed` unchanged).
