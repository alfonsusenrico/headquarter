# Design: Local file links and OSC 8 catch-up replay

## D1. Policy-scoped link matching in `hq-links`

Add `LinkPolicy<'a>` (`WebOnly` and `WebAndLocalFile { local_host: Option<&'a str> }`) and `LinkFinder::at_with(term, point, policy)`. Keep `LinkFinder::at(term, point)` as `WebOnly` so `hq-mobile` and any web-only callers stay unchanged.

- **Rejected alternative:** allowing `file:` globally in `LinkFinder::at` and filtering only on click. That would still show a pointing-hand cursor and hover underline on remote sessions and phones for links that cannot open locally.

## D2. Safe local `file:` parsing, canonicalization, and reveal classification

Add `parse_file_uri`, `resolve_local_file`, `display_preview`, `FileAction` (`Open(PathBuf)` / `Reveal(PathBuf)`), and `FileLinkError` (`InvalidUri` / `NotFound`) in `hq-links`.

- Accept `file:///abs/path`, `file://localhost/abs/path`, `file://<local_host>/abs/path` (case-insensitive, tolerating `.local` suffix mismatch), and relative `file:rel/path` resolved against the session's `cwd`.
- Reject non-local host authorities, NUL bytes (`0x00` or `%00`), and invalid UTF-8 escapes. Strip `?query` and `#fragment` (extracting `#L<n>` for preview) and fall back to stripping trailing `:line` / `:line:col` when the full path does not exist.
- Canonicalize the existing path (stripping the Windows `\\?\` verbatim prefix) before classifying it so a symlink named `safe.pdf` pointing to `Calculator.app` is classified by both requested and canonical paths.
- Classify as `FileAction::Reveal` when either path has a launcher/bundle/installer extension (`.app`, `.pkg`, `.mpkg`, `.dmg`, `.command`, `.tool`, `.workflow`, `.action`, `.scpt*`, `.applescript`, `.osa`, `.inetloc`, `.webloc`, `.terminal`, `.prefpane`, `.qlgenerator`, `.kext`, `.xpc`, `.exe`, `.bat`, `.cmd`, `.com`, `.msi`, `.msp`, `.ps1`, `.vbs`, `.vbe`, `.scr`, `.pif`, `.lnk`, `.jar`, `.jnlp`, `.desktop`, `.appimage`, `.run`, plus `.js`/`.jse`/`.wsf`/`.wsh`/`.hta` on Windows), or on Unix when a non-directory `+x` file has no extension or starts with ELF/Mach-O/MZ magic bytes.
- **Rejected alternative:** hard-blocking executable targets with an error toast. The owner chose reveal-in-Finder so clicking a link to a built app or installer remains useful without executing untrusted binaries.

## D3. Background OS launcher through `process::quiet`

In `crates/hq-app/src/terminal/view.rs`, resolve and invoke the platform opener/revealer on `cx.background_executor()` using `crate::process::quiet` with null stdio and `.status()` so:

- Launch Services / filesystem resolution never blocks GPUI rendering.
- Child processes are reaped cleanly with zero zombies.
- macOS uses `/usr/bin/open <path>` and `/usr/bin/open -R <path>` ("Revealed in Finder"), Linux uses `xdg-open <path>` and `xdg-open <parent>` ("Revealed in file manager"), and Windows uses `explorer.exe <path>` and `explorer.exe /select, <path>` ("Revealed in Explorer").
- Missing targets show `"File not found"`, invalid URIs show `"Could not open link"`, and failed launches show `"Could not open file"` / `"Could not reveal file"`.

## D4. Hover target preview pill with WCAG AA contrast

While hovering any clickable link in `TerminalView`, show a single-line truncated preview pill displaying web URLs verbatim or decoded `~`-shortened local paths (`links::display_preview`).

- Compute surface, border, and text colours from the pane's active background and cursor colour via `theme::mix` and `theme::readable(..., 4.5)` so contrast meets WCAG 2.2 AA in every light, dark, and custom theme.
- Place at bottom-left by default, moving to top-left when `ended` is visible or the hovered cell is within the bottom 3 rows so the pill never obscures the hovered link or the session-ended banner.

## D5. Preserving OSC 8 hyperlinks in `TerminalBuffer::snapshot()`

In `crates/hq-daemon/src/snapshot.rs`, track `active_link: Option<String>` across cells during snapshot serialization:

- Read `cell.hyperlink()`, rejecting empty URIs or URIs containing control characters (`char::is_control`), and emit `\x1b]8;;{uri}\x07` / `\x1b]8;;\x07` on transitions.
- Close active links before non-wrapped `\r\n` and before final cursor positioning so links never bleed into margins or future output.
- Count cells carrying a hyperlink as non-blank in `row_content_len` so trailing linked spaces survive replay.
- **Data/protocol impact:** none; snapshots remain standard VT byte streams parsed by `alacritty_terminal`.
