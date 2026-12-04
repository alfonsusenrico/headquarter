# Design

## D1. Pane header action controls (`workspace/header.rs`)
- Reserve `HEADER_ACTIONS_PX = 76.0` when computing `HeaderLine::fitted(width)` so model/cost/branch drop in priority order before anything crowds the buttons.
- `>_` Shell button (`id("header-shell")`): shown when the session is live and hosted (`session.live && session.external.is_none()`), highlighted with `chrome.accent` text and tinted active fill while `self.shell_panels.contains(&session.id)`, tooltip `Shell panel (⌘T)` / `Shell panel (Ctrl-Shift-T)`, invokes `self.toggle_shell(window, cx)`.
- `?` Shortcuts button (`id("header-shortcuts")`): always shown on the session header, tooltip `Keyboard shortcuts (⌘/)` / `Keyboard shortcuts (Ctrl-Shift-/)`, invokes `self.toggle_shortcuts(window, cx)`.
- Both buttons call `.when(cfg!(windows), |control| control.occlude())` so clicking them on Windows never starts a window drag.

## D2. First-run `Ready` card (`setup.rs`)
- Adds `⌘T` / `Ctrl-Shift-T` — `"Built-in shell panel"` right below `"Next one that needs you"`.
