# Proposal: Local file links and OSC 8 catch-up replay

Approved by owner: 2026-12-08 (chose reveal in Finder/file manager for blocked executable targets, and held `v0.7.0` PR #178 so this ships in `v0.7.0`).

## Problem

Agents such as Antigravity (`agy`), Claude Code, and Codex render clickable OSC 8 hyperlinks to local files (`file:///path/to/file.pdf`, `file:///path/to/file.py#L10-L20`) in terminal output. In Headquarter those links appeared underlined in the agent's colours, yet clicking them did nothing for three reasons:

1. `hq-links` rejected every non-`http(s)` URI, including `file:`.
2. `hq-daemon`'s `TerminalBuffer::snapshot()` omitted OSC 8 hyperlink sequences during catch-up replay, erasing every OSC 8 link (both `https://` and `file://`) whenever the owner switched sessions and reattached.
3. Passing raw `file://` URLs with spaces, `#L10-L20` fragments, or hostnames through `NSURL::initWithString_` fails on macOS and would launch `.app` bundles or installers instead of safely revealing them.

## Expected Outcome

- Clicking an OSC 8 or plain-text local `file://` link in a local desktop terminal pane (or shell panel) opens documents, media files, source files, and folders in the OS default app.
- Clicking a local `file://` link pointing to an application bundle, installer, script launcher, extensionless executable, native binary, or symlink to any of them reveals the canonical target in Finder (macOS), Explorer (Windows), or the system file manager (Linux) instead of executing it, and shows a brief confirmation note.
- Hovering any clickable link displays an AA-contrast preview pill of the target URL or decoded `~`-shortened local path, shifting to the top edge when hovering near the bottom of the pane.
- Switching sessions and reattaching preserves OSC 8 hyperlinks in `TerminalBuffer::snapshot()` catch-up output.
- Remote desktop sessions and the Android phone app continue to allow `http(s)` links only and ignore `file:` links.

## Non-goals

- Opening non-`http`/`https`/`file` schemes (`ssh:`, `vscode:`, `javascript:`, etc.).
- Opening remote host files over the network from a remote desktop or phone client.
- Editor-specific line jumping (`--goto` flags per editor); line fragments are stripped cleanly when opening and displayed in the hover preview.

## Capabilities and standards

No new capability is added. Existing desktop UI standards apply (WCAG 2.2 AA contrast in light and dark themes, no `Command::new` outside `process::quiet`, no UI thread blocking on OS launchers).

## Verified agent CLIs

- Antigravity `agy` 1.5.1 (OSC 8 Markdown `file://` hyperlinks with `#L10-L20` fragments and display labels).
- Claude Code 2.1.92 and Codex 0.118.0 (`FORCE_HYPERLINK=1` OSC 8 `https://` and `file://` links).
