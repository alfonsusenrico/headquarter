# Add `hq backup export/import` workspace migration and `hq doctor`

Status: approved by the owner on 2026-12-04 (`research/notes/2026-12-04-roadmap-plan.md`, Phase 4, D4.1 + D4.2).

## Why

Moving Headquarter to a new computer or OS today requires manually copying a live SQLite database (risking WAL corruption), settings, and custom themes, and fixing stored project paths by hand. Providing a safe, standalone `hq backup` command works for every public Headquarter user and gives `pakem migrate` a clean hook without Headquarter ever modifying `~/.claude`, `~/.codex`, or `~/.gemini`.

## What Changes

- Add `hq_store::backup` (`crates/hq-store/src/backup.rs`) using SQLite's online `VACUUM INTO` snapshot, `PRAGMA quick_check`, `cwd` prefix remapping, and SHA-256 file checksumming.
- Add `hq backup export <archive.tar.gz> [--include-keys]` and `hq backup import <archive.tar.gz> [--remap OLD=NEW]... [--include-keys] [--dry-run] [--force]` in `crates/hq-cli/src/backup.rs`.
  - Plain `.tar.gz` archive excluding `remote.key` and `remote_devices` by default (D4.2); `--include-keys` opts in with explicit warning and `0600` permissions.
  - Strict archive member validation (no absolute paths, no `..` traversal, allow-listed entries only) and per-file SHA-256 verification before import.
  - Refuses overwriting a running host's data directory unless `--dry-run`.
- Add `hq doctor` in `crates/hq-cli/src/backup.rs` reporting host status, data/config paths, SQLite integrity & counts, login-shell PATH status, and installed agents' `--help` contract flags (zero tokens).

## Non-goals

- Reading or modifying `~/.claude`, `~/.codex`, or `~/.gemini` (agent transcript migration stays in `pakem migrate --agent-sessions`).
- Protocol changes (stays on Protocol 17).

## Capabilities

No new capabilities added (`database`, `deployed` unchanged).
