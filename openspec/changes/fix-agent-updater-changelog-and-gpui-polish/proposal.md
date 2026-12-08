# Fix Agent CLI updater, What's new Markdown, and GPUI terminal polish

Status: approved by the owner on 2026-12-08 (`research/notes/2026-12-08-v060-post-soak-audit.md`, PR 3).

## Why

Post-v0.6.0 real-world usage and audit surfaced critical Agent CLI updater, changelog, and desktop UI defects:
1. On Linux, the Agent updater PTY master returned `EIO` on normal exit 0, causing every Linux update to report failure.
2. Clicking "Update now" disabled the button after focusing it, stranding keyboard focus and preventing `sudo` password entry and `Ctrl+C`.
3. Closing or replacing the updater modal leaked the child process and blocked the reader OS thread; Caps Lock, Option symbols, dead keys/IME, and `Cmd+V`/`Ctrl+Shift+V` paste were broken; `$SHELL -l -c` broke on `tcsh` and version managers; Intel `/usr/local/bin/*` was misclassified as Homebrew; `sudo` detection missed root-owned `@scope/pkg` or binary dirs and ignored supplementary groups; `yarn`/`fnm` and scrollback output were missing.
4. Usage popovers always showed a fallback "Update CLI…" button even when no update existed, stayed stale when an agent was updated outside Headquarter (for long-running weekly sessions), ran remote-host updater UI with merged session counts, ignored `updates.check = false`, and wiped cached versions on partial offline failures.
5. "What's new" rendered raw `**` and `` ` `` Markdown markers and dropped preamble paragraphs (such as Protocol 18 upgrade notices).
6. Sustained PTY bursts never yielded to the foreground executor; focused block cursors hid the second character of 2-cell narrow text runs; the macOS 80 ms display-link stop thrashed against the 83.3 ms 12 fps sidebar pulse; `window_visible` initialized to `true` and the 1 s settings reload timer ran even when `live_reload = false`; restoring a moved folder locally did not clear `folder_gone` and `locate_and_resume` errors were overwritten; the header `>_` Shell button appeared on `Pane::Details`.

## What Changes

- Treat PTY master read errors as EOF in `AgentUpdateModal`, retain focus across `"Update now"` and modal clicks, clean up child/master in `LocalPty::drop`, block modal-replacing actions while running, wire `EntityInputHandler` + `Cmd+V`/`Ctrl+Shift+V` paste, execute commands directly with manager/binary `PATH` (and `sudo env PATH=...`), and include bounded scrollback history.
- Use POSIX `rustix::fs::access(W_OK)` in `hq-discovery::update`, check `node_modules` + package + scope + binary parent writability, fix Intel `/usr/local` Homebrew detection, and add `yarn` and `fnm`.
- Remove the fallback `"Update CLI…"` button when no update is detected, gate Usage update actions to local hosts with `local_sessions()`, detect external CLI updates with zero idle polling via file `stat` fingerprints on window activation / Usage open / Usage Refresh + 24 h TTL, honor `updates.check = false`, merge partial npm cache refreshes, and store the cache under `hq_signals::paths::data_dir()`.
- Parse inline Markdown (`**bold**`, `` `code` ``) and release-note preamble paragraphs in `hq-app::update`, rendering them via `StyledText` in `workspace/update.rs`.
- Yield once to the foreground executor on full PTY batches, restrict single-run cursor color inversion to `run.cells == 1 || run.wide`, raise macOS `IDLE_DISPLAY_LINK_STOP` to `110 ms`, initialize `window_visible` from `window.is_visible()` and skip the 1 s reload timer when `!live_reload`, evaluate live local `Path::is_dir()` for `folder_gone` and preserve `resume_failed`, and gate header `>_` Shell on `Pane::Terminal`.

## Non-goals

- Protocol changes (stays on Protocol 18).
- Background polling timers for CLI versions.

## Capabilities

No new capabilities added (`database`, `deployed` unchanged).
