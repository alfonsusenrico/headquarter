# Changelog

All notable changes to Headquarter. Versions follow [Semantic Versioning](https://semver.org).

## 0.8.6 (2027-01-01)

Protocol stays at 18 so `0.6.0` to `0.8.5` hosts, desktops, and phones remain compatible. The host
decides the status, so update your servers too. The Android app carries the new version number with no
other changes.

- **Claude Code stays "working" while it compacts**: when Claude compacted a long conversation in the
  middle of a turn, its session turned idle until Claude used its next tool. If the turn ended before
  that, the reply was not marked unread and you were not notified. Both are right now.
- **`/compact` tells you when it is done**: if you look at another session meanwhile, the session is
  marked unread and you are notified, as for any other turn.
- **Security**: updated `zbus`, used on Linux, for RUSTSEC-2026-0752.

## 0.8.5 (2026-12-31)

Protocol stays at 18 so `0.6.0` to `0.8.4` hosts, desktops, and phones remain compatible. The host
decides the status, so update your servers too. The Android app carries the new version number with no
other changes, and shows the new status once the computer is updated.

- **See when Claude Code is only waiting**: when Claude's turn has ended but something it started still
  runs, such as a build or a background agent, the session now says "background" instead of "working".
  Its reply stays marked unread until you look, and the session says "working" again when Claude
  continues. You are still notified only once the background work has ended.
- **Background work beside a busy session**: a small teal mark before "working" shows that something
  else still runs. Hover over it to see what, such as "1 shell still running". The session header shows
  it too.
- **Correct counts**: one background command of Claude Code counts as one shell, no longer as one agent
  and one shell.
- **Narrow windows**: the session header keeps room for these counts instead of dropping them.
- **Before you close or update**: closing a session that says "background" names the work it would
  stop, and the agent update window counts such a session as working.

## 0.8.4 (2026-12-30)

Protocol stays at 18 so `0.6.0` to `0.8.3` hosts, desktops, and phones remain compatible. Sending files
other than images needs both the new Android app and an updated computer.

- **Send several files of any kind from the Android app**: the attach key now opens Android's file
  picker for photos and any other file, up to 10 at once and 100 MB each. Long-press the first one to
  choose several. A banner shows the progress, with Cancel, and says when a file didn't arrive and
  why. Leaving the session stops the rest.
- **Photos** still go as images the agents can read, and work with a computer that is not updated yet.
- **Other files** keep their name, and their path lands in the agent's input box. The computer keeps
  them private and deletes them after 7 days, or when you close the session.

## 0.8.3 (2026-12-30)

Protocol stays at 18 so `0.6.0` to `0.8.2` hosts, desktops, and phones remain compatible. The copy fix
is for macOS, and the security update is for Linux. The Android app carries the new version number
with no other changes.

- **Clean copies from Claude Code on macOS**: text copied with the mouse could paste with symbols,
  such as `‚Üí` in place of an arrow. Claude Code also copies with the Mac's `pbcopy`, which misread
  the text because an app opened from the Dock has no language setting. Agents, shell panels and agent
  updates now start with a UTF-8 one, unless you set your own. Restart sessions that are already open
  to get it.
- **Security**: updated `zbus` and `zvariant`, used on Linux, for RUSTSEC-2026-0740 and
  RUSTSEC-2026-0741.

## 0.8.2 (2026-12-29)

Protocol stays at 18 so `0.6.0` to `0.8.1` hosts, desktops, and phones remain compatible. Most of
these fixes are in the host, so update your servers too. The Android fixes need the new Android app.

- **Opening an `agy` session no longer scrolls through the whole chat**, on the desktop and the
  phone. Headquarter no longer makes `agy` print everything again when the size has not changed, and
  otherwise shows only the finished screen. The host now keeps up to 10,000 lines of each session
  (1,500 before). A phone gets the latest 1,500. Resuming a stopped `agy` chat still prints it once.
- **The Android app follows your network**: after leaving Wi-Fi, an open session continues in about 7
  seconds instead of 15. Back on Wi-Fi, it returns to the direct connection in about 7 seconds
  instead of 20 to 40.
- **The Android app keeps your session open** when you rotate the phone or switch between light and
  dark, with the text you have typed.
- **Clearer text on Android**: the `⏺` mark is a plain dot instead of an emoji, strikethrough is
  drawn, and hidden text stays hidden.
- **No more frozen terminal**: when an agent starts a screen update and never finishes it, the desktop
  and Android apps now show it instead of standing still.
- **Codex's startup questions** (trusting a folder, hooks, an update) now show the session as needing
  you.
- **Usage details**: Claude's reset time is read when its date names a year, so Fable's week no longer
  says "reset time unknown". When `agy` cannot read its usage, the details say whether Google wants
  the account verified or the service cannot be reached.
- **Checks after an agent update** no longer blame a new `agy` version for an account or connection
  problem, and Codex's check is no longer skipped because its last folder was deleted.
- **Security**: updated `zbus`, used on Linux, for RUSTSEC-2026-0724.

## 0.8.1 (2026-12-23)

Protocol stays at 18 so `0.6.0`, `0.7.x` and `0.8.0` hosts, desktops, and phones remain compatible.
The fix is in the host, so update your servers too. The Android app carries the new version number
with no other changes.

- **Claude usage reads again**: Claude Code now adds a note beside its weekly limit while a promotion
  runs ("Up to 2x"), and Headquarter could no longer read that screen. The usage details stayed on
  "Couldn't update since", and the weekly limit of a single model, such as Fable, stopped updating.
  Headquarter now ignores such notes.

## 0.8.0 (2026-12-22)

Protocol stays at 18 so `0.6.0` and `0.7.x` hosts, desktops, and phones remain compatible. The new
view is in the desktop app only. The background command fix is in the host, so update your servers
too. The Android app carries the new version number with no other changes.

- **Office view**: see your sessions as people in a small pixel-art office, one room per group.
  Working sessions type at their desks, those that need you queue in your office with a "?" or "!",
  unread replies wait at the desk with an envelope, idle sessions wander off to the lounge, the
  courtyard, the games or the campfire, and inactive ones are lit windows at home. Background agents
  show as small robots beside the desk. Sessions running in another terminal, on a host that cannot
  be reached, with an `agy` plan to review, or open on your phone each have their own look.
- **Opening it**: press **Cmd-3** (Ctrl-Shift-3 on Linux and Windows), click the building button
  beside the search field or in the icon rail, or choose **Window > Office** on macOS. Click a
  person to open that session, or choose one with the arrow keys and Enter. Escape goes back. The
  session you were looking at stays attached, and a reply that arrives meanwhile stays unread.
- **What it costs**: it draws 12 times a second, only while it is open in a visible window. With 16
  sessions on an Apple silicon laptop that came to about 6% of one core, against about 3% with the
  office closed. With macOS's Reduce Motion on, it is a still picture. Nothing about the office is
  stored or logged.
- **Background commands always show**: on a busy machine, a command Claude Code started in the
  background could be missed, so its session never showed it as background work. Headquarter now
  takes in the start of a background command before the command runs.
- **Known limits**: the office has not been tried on real Linux or Windows screens yet, and it does
  not read those systems' reduced motion setting, so it keeps moving there until you close it.

## 0.7.1 (2026-12-09)

Protocol stays at 18 so `0.6.0` and `0.7.0` hosts, desktops, and phones remain compatible.

- **No terminal re-renders on Android keyboard show/hide**: the Android app now keeps the session
  PTY at its resting keyboard-closed height instead of sending frame-by-frame resize events during
  the soft keyboard animation, so `agy` and other agents no longer clear and re-render when the
  keyboard opens or closes. While the keyboard is open, the terminal smoothly pans a local viewport
  to keep the active prompt box and visible cursor above the key row, maps taps, links, and scroll
  drags back to full-grid rows, and debounces pinch-to-zoom and rotation resizes so only one clean
  resize is sent after settling.

## 0.7.0 (2026-12-08)

Protocol stays at 18 so `0.6.0` hosts, desktops, and phones remain compatible. Update your desktop
app, servers, and Android app together to get the full set of sidebar, updater, daemon, and mobile
fixes.

- **Clickable local file links and OSC 8 snapshot replay**: local desktop terminal panes and shell
  panels now support OSC 8 and plain-text local `file:` links (including spaces, `#L10-L20` /
  `:10:5` suffixes, and local hostnames) from `agy`, Claude Code, and Codex, opening documents,
  media, source files, and folders in the default app while revealing application bundles,
  installers, launcher scripts, native binaries, extensionless executables, and symlinks to them in
  Finder, Explorer, or the system file manager instead of executing them. Hovering any link shows
  an AA-contrast preview pill, catch-up snapshots preserve OSC 8 hyperlinks across session
  reattaches, and remote desktop sessions and Android remain web-links only.
- **Floating replied pills and background + unread status**: replaces the pinned Replied strip with
  centered floating `↑ N replied` and `↓ N replied` pills that appear only when unread sessions (or
  collapsed groups with unread replies) are scrolled off-screen; clicking a pill expands the group
  if needed, scrolls to the nearest replied session, and opens it. Sessions that finish a main reply
  while background work is still running now show a bold title, teal `background` label, and an
  unread accent dot on the background glyph until viewed.
- **Antigravity CLI (`agy 1.5+`) status line, subagents, and faster usage**: hosted `agy` sessions
  now inject a per-session `--settings` status line (chaining your own `statusLine` if enabled and
  never editing `~/.gemini`) to populate the pane header with model, context meter, and cost, track
  running subagents and background tasks (`task_count`), bind conversation IDs immediately, and push
  live quota windows and subscription tier without storing personal details. Standalone quota checks
  now prefer `agy usage --json` (~3.7 s) with automatic fallback on older builds.
- **Agent CLI updater and release notes**: hides the fallback **Update CLI…** button when no update
  is detected, detects CLIs updated outside Headquarter on window activation, Usage open, and Usage
  Refresh with zero idle polling (plus a 24-hour upstream TTL), checks real path writability before
  `sudo` escalation with `PATH` preserved, fixes Linux PTY `EIO` exit handling, keeps keyboard focus
  and paste/IME working inside the updater terminal, and renders inline `**bold**` and `` `code` ``
  markdown cleanly in **What's new**.
- **Daemon lifecycle, VT snapshots, and Codex rebind**: fixes live Claude sessions sticking in
  dimmed `Inactive` after in-process `SessionEnd` hooks (`/clear`, `/compact`, `/resume`, `/fork`),
  registers Claude's `Interrupt` hook, restricts moved-folder `Resume --cwd` to desktop clients,
  moves Codex `/new` rollout rebinding off the PTY pump while preventing rollout theft across live
  or external sessions, fixes VT catch-up snapshot alignment and lock order, cleans up Claude usage
  probe process groups, and caches folder probes off hot broadcast paths.
- **Mobile, Android, and backup security**: buffers interleaved remote frames during chunked session
  list loading, hides **Resume Session** on Android when a session's folder moved (showing desktop
  relocation steps instead), fixes the 45-second offline timer across cold starts and device sleep
  (`ON_RESUME`), hardens `hq backup import` against symlink escapes and un-manifested databases,
  validates `config.toml` in `hq doctor`, and updates `serde_json` to `1.0.157`.

## 0.6.0 (2026-12-05)

Update your phone app, this computer and your servers together: this release moves to protocol 18
for chunked session lists and moved-folder recovery.

- **In-app coding-agent CLI updater**: Headquarter detects how your local `claude`, `codex` and
  `agy` CLIs were installed (Homebrew, npm/pnpm/yarn/bun/volta/nvm/fnm/asdf/mise, native binary or
  settings-pinned path) and checks daily for newer versions. A quiet dot on the Usage ring and an
  Update button in Usage details open the updater modal with active-session warnings, a copyable
  command, an interactive local runner on macOS and Linux and an automatic post-update contract
  check.
- **Unread visibility and pane controls**: a collapsible **Replied** strip above sidebar groups
  surfaces unread replies, folded groups and the collapsed icon rail show steady unread dots, and
  `⌘K` (`Ctrl+Shift+K` on Linux and Windows) jumps to the next replied session. The terminal pane
  header now shows `>_` Shell and `?` Shortcuts buttons on macOS, Linux and Windows.
- **Moved-folder recovery, custom agent args and scale**: hosts report when a session's folder no
  longer exists. For Codex and `agy`, click **Locate folder…** in the pane (or run
  `hq resume <session> --cwd <path>`) to relocate and resume it. For Claude Code, Headquarter
  explains Claude's original-folder path lock without touching `~/.claude`. Configure persistent
  per-agent flags with `[agents.<id>] extra_args` in `settings.toml`. Session lists now stream in
  compact chunks so workspaces with thousands of sessions load cleanly under frame size limits.
- **Workspace migration and diagnostics**: `hq backup export` and `hq backup import` move your
  session index, settings, themes and sidebar state between machines with SHA-256 verification,
  `--remap` folder rewriting, `--dry-run` previews and opt-in `--include-keys` (private keys stay
  excluded by default). `hq doctor` checks host paths, SQLite integrity, `PATH` and discovered
  agent contracts.
- **Clean catch-up replay and lower idle CPU**: late-attaching desktops and phones receive a
  compact host-side VT snapshot instead of raw spinner bursts, avoiding corrupted escape sequences
  and phantom setup-time replies. Idle macOS windows stop the display link after 80 ms, hidden
  windows pause periodic timers and sidebar animations, relative-age ticks align to exact minute
  and hour rollovers and terminal rendering caches shaped rows and batches PTY reads.
- **Reliability fixes**: hidden Claude usage probes tear down cleanly on hangup and wait for the
  login shell `PATH` before reporting missing CLIs. Codex `/new` rebinds cleanly to the new
  conversation. Pairing QR codes render cleanly in TrueColor and 256-color terminals, and the
  Android app shows an offline notice after 45 seconds of failed reconnection.

## 0.5.0 (2026-12-04)

Update your phone app, this computer and your servers together: this release moves to protocol 17
for phone notifications and faster relayed scrolling.

- **Phone notifications when your phone was used last**: turn on Session notifications in the
  Android app's Settings to get notified when an agent needs you, finishes replying (after a
  10-second quiet window) or fails to start, even while the app is in the background or the screen
  is locked. As soon as you interact with Headquarter on your Mac or Windows desktop, the phone
  stops watching and clears alerts immediately. Notifications respect Do Not Disturb, redact
  session titles on the lock screen when App Lock is on, open the session when tapped and never
  store or log titles.
- **Smoother phone scrolling and faster relays**: computers now pick the lowest-latency n0 relay
  automatically and fall back across relays if the relay changes. Phone scroll drags pipeline
  batches instead of waiting one round trip at a time, and subscribed usage checks no longer stall
  interactive replies.
- **Reliability and resource fixes**: closes leaked sockets, tasks and stale remote streams across
  the host, desktop app and phone. Desktop UI actions stay non-blocking on slow remote links, `agy`
  plan reviews stay quiet in notifications, `~/` paths work on Windows, and theme files and
  installs are hardened.

## 0.4.3 (2026-12-03)

- The Windows desktop recognizes Ctrl+Shift+1, Ctrl+Shift+2 and Ctrl+Shift+/ for sidebar focus,
  terminal focus and the shortcuts window. You can drag or double-click the terminal header.
- A running session keeps its hosted status when another Claude process uses the same
  conversation. The host records the source of status changes for troubleshooting.
- A remote desktop terminal reconnects when its stream drops. The pane shows when typing
  cannot reach the host, and the sidebar and terminal share the recovered connection.

## 0.4.2 (2026-11-16)

Update the phone app, this computer and your servers together: the fixes are on both sides.

- The phone no longer reconnects while you scroll. A command sent while a piece of output was
  half received could cut it, and the phone then dropped the connection and dialled again.
- Scrolling a fullscreen agent on the phone keeps up with your finger. The phone sends the next
  scroll only once the one before it has come back, so a slow connection scrolls in bigger steps
  instead of freezing behind a queue of repaints.
- Opening a fullscreen session on the phone, or reconnecting to one, shows it laid out for the
  phone within a moment, instead of replaying old screens drawn for another window first.
- The phone app's log says why each connection ended, without any of your content.

## 0.4.1 (2026-11-14)

- A release candidate is now offered its own release. An app on 0.4.0-rc.2 said it was on the
  latest version after 0.4.0 came out. From now on, a candidate offers its release once it's
  published, with that release's notes in What's new. If you run 0.4.0-rc.2, this is the update
  your app offers.
- After an update, an app on a release finds a host still on that release's candidate and offers
  Restart to finish update.
- The update window and Check for Updates… name the version you run as it is, for example
  "Headquarter 0.4.0-rc.2 is the latest version."

## 0.4.0 (2026-11-13)

Every computer's sessions in one list, a Windows setup, and clearer word when a computer can't be
used. Only the desktop app talks differently to other computers, and it still speaks protocol 16:
hosts on 0.3 keep working with it, and phones need no update.

- One list for every computer. The sidebar shows this computer's sessions and every paired host's
  together, with no switching between hosts. Sessions from another computer carry its name; this
  computer's carry none.
- Groups with the same name merge: an "ops" group on your Mac and one on your server show as one
  "ops". Dragging a session into a group its computer doesn't have yet makes that group there.
  Renaming, colouring, folding, ordering and deleting a group apply on every computer that has it.
- The Hosts menu at the top of the sidebar lists each computer with its state, Connect to a
  Host…, and Forget, which now asks first.
- When a computer can't be reached, only its sessions dim and the sidebar says "Reconnecting to
  <name>…". The others keep working.
- When the app can't use one of your computers, the sidebar says why and what to do, for example
  "server needs an update: it runs Headquarter 0.2.0-alpha.2, this app 0.4.0." The Hosts menu
  shows it on the computer's row. After you update the older side, that computer's sessions come
  back within 30 seconds by themselves, and Reconnect all in the Hosts menu tries every computer
  that isn't connected at once.
- New Session asks where to start: "Start on" lists your computers, starts on the selected
  session's computer, and shows that computer's folders.
- The usage rings show one computer's usage: this computer's when it runs a host, else the first
  computer you paired. Choose another under "Usage from" in the usage details; the app remembers
  it. Selecting a session no longer switches the rings, so another computer's unreadable usage no
  longer looks like this one's. The Usage window (⌘U) still shows the selected session's computer.
- Notifications from another computer name it in their title, for example "fix login · server".
- A computer's name on a narrow row keeps its first four characters ("msig…") instead of
  shrinking to "…".
- Windows: `headquarter-setup-x86_64.exe` replaces the zip. It installs Headquarter for you alone,
  with no administrator prompt, adds it to the Start menu (and, if you tick it, the desktop), and
  updates in place when you run a newer one. Remove it in Settings ▸ Apps. Your settings and
  paired hosts stay. SmartScreen asks once (More info ▸ Run anyway).
- Windows: opening the app no longer flashes console windows. The app has its icon in Explorer,
  the taskbar and Alt+Tab, and minimize, maximize and close buttons at its top right, with
  Windows' snap layouts.
- Windows: sessions on another computer no longer say their folder doesn't exist.
- Headquarter now includes SQLite 3.54.1, which fixes a security issue when a database file is
  opened next to a mismatched write-ahead log, and `rustix` 1.1.6 (RUSTSEC-2026-0486).

## 0.4.0-rc.2 (2026-11-10)

A release candidate for 0.4.0, and the first with a Windows setup. The app's update check skips
it; install it with the line below, or on Windows with the setup.

- Windows: `headquarter-setup-x86_64.exe` replaces the zip. It installs Headquarter for you
  alone, with no administrator prompt, adds it to the Start menu (and, if you tick it, the
  desktop), and updates in place when you run a newer one. Remove it in Settings ▸ Apps. Your
  settings and paired hosts stay.
- Windows: opening the app no longer flashes console windows. The app has its icon in Explorer,
  the taskbar and Alt+Tab, and minimize, maximize and close buttons at its top right, with
  Windows' snap layouts.
- Windows: sessions on another computer no longer say their folder doesn't exist (a 0.3 bug,
  fixed since 0.4.0-alpha.1).
- When the app can't use one of your computers, the sidebar says why and what to do, for example
  "server needs an update: it runs Headquarter 0.2.0-alpha.2, this app 0.4.0-rc.2." The Hosts
  menu shows it on the computer's row.
- After you update the older side, that computer's sessions come back within 30 seconds by
  themselves. Reconnect all in the Hosts menu tries every computer that isn't connected at once.
- A computer's name on a narrow row keeps its first four characters ("msig…") instead of
  shrinking to "…".
- Headquarter now includes SQLite 3.54.1, which fixes a security issue when a database file is
  opened next to a mismatched write-ahead log.

Try it:

```sh
curl -fsSL https://github.com/alfonsusenrico/headquarter/releases/download/v0.4.0-rc.2/install.sh | HQ_VERSION=0.4.0-rc.2 sh
```

## 0.4.0-rc.1 (2026-11-10)

Not released: the new Windows setup job stopped at its version check, before building the setup.

## 0.4.0-alpha.1 (2026-11-09)

A pre-release for trying every computer's sessions in one list. The app's update check skips it;
install it with the line below. Only the desktop app changed: hosts on 0.3.1 work with it.

- One list for every computer. The sidebar shows this computer's sessions and every paired
  host's together, with no switching between hosts. Sessions from another computer carry its
  name; this computer's carry none.
- Groups with the same name merge: an "ops" group on your Mac and one on your server show as one
  "ops". Dragging a session into a group its computer doesn't have yet makes that group there.
  Renaming, colouring, folding, ordering and deleting a group apply on every computer that has
  it.
- The Hosts menu at the top of the sidebar lists each computer with its state, Connect to a
  Host…, and Forget, which now asks first.
- When a computer can't be reached, only its sessions dim and the sidebar says "Reconnecting to
  <name>…". The others keep working.
- New Session asks where to start: "Start on" lists your computers, starts on the selected
  session's computer, and shows that computer's folders.
- The usage footer and the Usage window show the selected session's computer.
- Notifications from another computer name it in their title, for example "fix login · server".

Try it:

```sh
curl -fsSL https://github.com/alfonsusenrico/headquarter/releases/download/v0.4.0-alpha.1/install.sh | HQ_VERSION=0.4.0-alpha.1 sh
```

## 0.3.1 (2026-11-09)

- A Codex session where nothing was sent now starts a new conversation when you resume it or the
  host restarts, instead of showing Codex's list of your other conversations.
- Codex's `/new` no longer marks a session "idle, not read yet": only a finished turn does.
- The phone says "MacBook is offline · 5m" when it can't reach your computer, and "Reconnecting
  to MacBook…" while it retries.
- `hq remote pair` draws its QR code dark on light in any terminal theme, so phone cameras read
  it, and prints the phone app's download link under it.

## 0.3.0 (2026-11-09)

- Control another computer's sessions. `hq remote pair` on a server (or Remote Control ▸ Pair a
  Phone or Computer on a Mac) shows a code; paste it into Connect to a Host… in the host switcher
  at the top of the sidebar. The other host's sessions, folders and terminals then work as this
  computer's do, and come back by themselves after a dropped connection. Stopping the host,
  pairing and removing devices stay on the host itself.
- The desktop app on Windows (alpha, x86-64, unsigned): a client of hosts on a Mac, Linux or a
  server, since Windows runs no host. Unzip `hq-app-x86_64-pc-windows-msvc.zip` and run
  `headquarter-app.exe`; SmartScreen asks once (More info ▸ Run anyway).
- Install the host and the app separately. `install.sh --host-only` sets up a server: the host
  alone, kept running as a user service (systemd on Linux, a LaunchAgent on macOS). `--app-only`
  installs just the app, for a computer that only controls hosts elsewhere, and `--full` both.
  Updates keep the parts you chose. The app archives no longer carry `hq`.
- Send images to an agent. On the phone, the new image key opens the photo picker; on the
  desktop, drop an image or paste a screenshot into a session on another computer. The image
  goes to the computer the agent runs on and its path lands in the agent's box, where Claude Code
  and Codex attach it. A HEIC photo or one over 10 MB is converted to JPEG on the phone first.
  The computer keeps images only for the agent: 7 days, or until the session is closed.
- Type straight into the agent on the phone. The text box is gone: tap the terminal and type into
  the agent's own input box, with autocorrect, swipe and voice typing. The keyboard's Enter starts
  a new line in Claude Code and Codex; the ⏎ key sends.
- Move the cursor on the phone: ← and → in the key row, or tap where you want it on the agent's
  input line.
- Tap a link on the phone to open it in the browser; a long press copies it.
- Claude usage no longer falls back. An idle Claude session could report its older numbers as new
  ones, so the week showed 58% after `/usage` said 59%. The panel now keeps the higher share
  within the same window, and a new week starts fresh.
- Headquarter checks an agent after it updates. When Claude Code, Codex or agy changes version,
  the host checks the new version once, without sending a prompt: that it still reports its
  status as it starts, and that its usage still reads. If a check fails, a notice names the agent,
  its version and what no longer works. `hq agents --check` runs the same checks now.
- `hq stop` says when a service started the host again, instead of reporting that it did not
  stop.
- The Android app is built for 64-bit (arm64) phones.
- Protocol 16: update the host, the desktop app and the phone app together.

## 0.3.0-rc.2 (2026-11-09)

A release candidate that checks the changed release pipeline: both Mac builds now run on GitHub's
`macos-15` image (0.3.0-rc.1 stopped there, since GitHub retired `macos-14`), the Android APK is
built for arm64 phones only, and every GitHub Action is pinned to a commit. The full notes come
with 0.3.0.

## 0.3.0-rc.1 (2026-11-09)

Not released: its Mac builds could not start on GitHub's retired `macos-14` image.

## 0.2.0-alpha.2 (2026-11-03)

A pre-release. The app's update check skips it; install it with the line below.

- Headquarter checks an agent after it updates. When Claude Code, Codex or agy changes
  version, the host checks the new version once, without sending a prompt: that it still
  reports its status as it starts, and that its usage still reads. If a check fails, a notice
  names the agent, its version and what no longer works (for example "Claude Code 2.1.316:
  Headquarter can't read its usage."), once per version. Passing checks stay quiet.
- `hq agents --check` runs the same checks now and exits with 1 when one fails.

Try it:

```sh
curl -fsSL https://github.com/alfonsusenrico/headquarter/releases/download/v0.2.0-alpha.2/install.sh | HQ_VERSION=0.2.0-alpha.2 sh
```

## 0.2.0-alpha.1 (2026-11-03)

A pre-release for trying Headquarter across computers. The app's update check skips it; install
it with the line below.

- Control another computer's sessions. `hq remote pair` on a server (or Remote Control ▸ Pair a
  Phone or Computer on a Mac) shows a code; paste it into Connect to a Host… in the new host
  switcher at the top of the sidebar. The other host's sessions, folders and terminals then work
  as this computer's do, and come back by themselves after a dropped connection. Stopping the
  host, pairing and removing devices stay on the host itself.
- The desktop app on Windows (alpha, x86-64, unsigned): a client of hosts on a Mac, Linux or a
  server, since Windows runs no host. Unzip `hq-app-x86_64-pc-windows-msvc.zip` and run
  `headquarter-app.exe`; SmartScreen asks once (More info ▸ Run anyway).
- Install the host and the app separately. `install.sh --host-only` sets up a server: the host
  alone, kept running as a user service (systemd on Linux, a LaunchAgent on macOS).
  `--app-only` installs just the app, for a computer that only controls hosts elsewhere, and
  `--full` both. Updates keep the parts you chose. The app archives no longer carry `hq`.
- `hq stop` says when a service started the host again, instead of reporting that it did not
  stop.
- Protocol 15: update the host, the desktop app and the phone app together.

Try it:

```sh
curl -fsSL https://github.com/alfonsusenrico/headquarter/releases/download/v0.2.0-alpha.1/install.sh | HQ_VERSION=0.2.0-alpha.1 sh
```

## 0.1.24 (2026-11-02)

- Claude usage updates again. Claude Code 2.1.316 stopped showing the five-hour session window
  in `/usage`, and Headquarter treated the screen as unreadable, so Claude's usage stayed on an
  old reading after sessions and after Refresh. It now reads the weekly windows on their own, and
  Claude's usage shows the week (and the per-model week) without a five-hour ring.

## 0.1.23 (2026-10-31)

- Updates restart only when you say so. If sessions are busy and you choose Wait, the update
  installs right away and Headquarter no longer restarts by itself once they go quiet. The
  sidebar's button then reads Update Now: it restarts at once when nothing is busy, and otherwise
  names the busy sessions and lets you restart now or later.

## 0.1.22 (2026-10-31)

- Remote control follows your phones. It runs while at least one phone is paired, and while a
  pairing code is showing, and stops when you remove the last phone. There is no switch any more:
  the Remote Control window always shows the phone app's QR code, and Pair a Phone turns remote
  control on. `hq remote on` and `hq remote off` are gone; `[remote] enabled` in the settings file
  is ignored. A phone removed while it is connected now says it was removed.
- Quieter update checks. Check for Updates… with nothing new shows a small notice at the bottom
  right that slides away after 5 seconds, instead of a window over your session. A failed check
  stays until you close it.
- The Usage popover and window end with a total: Headquarter itself, all your sessions, and both
  together.
- Background work gets its own mark: "background" now ends with stacked layers instead of two dots.
- A usage ring near its limit stays red while its reading is old, paler than a fresh one, so a
  93% week never looks calm.
- The New session folder field starts empty; an empty field means your home folder.

## 0.1.21 (2026-10-31)

- "Replied" means done. A reply notification now comes once the session has stayed at its
  prompt for 10 seconds with no background work running, so an agent that carries on by itself
  no longer looks finished. Needs-you notifications stay immediate.
- Waiting for an update waits for real. "Wait until no session is busy" also waits for sessions
  with background work and for agy plans waiting for your review.
- Claude usage keeps updating while you work in your home folder. It is now read in a folder
  Claude Code trusts, and Refresh tries again at once after a failed read.
- Scroll Claude Code on your phone. Dragging the terminal scrolls full-screen agents the way your
  mouse wheel does on the desktop. On the phone, a reply whose background work still runs stays in
  its group as "background" until the work ends.

## 0.1.20 (2026-10-29)

- Sessions say what they still have going. When Claude Code's turn ends but a background agent,
  shell command or monitor it started is still running, the row says "background" (teal, with
  two still dots) instead of looking finished. The session's header lists what runs, such as
  "1 agent, 2 shells", with the agent's task. Codex sub-agents count too.
- Plans waiting for you. When agy ends a turn with a plan to review, the row says "review"
  (violet, with a diamond) until you approve or reject it.
- Both rise with working sessions in their group, and neither sends a notification. The phone
  app shows the same words and colours; update it too to see them there.
- Themes get the two new colours. Templates and your own theme files take them from their cyan
  and magenta, made readable on the sidebar; a theme file can set `background_work` and
  `review`, and the theme creator lists them under Status.

## 0.1.19 (2026-10-29)

- Light themes that read as light. Claude Code now draws its light colours in a light theme
  (a plain light, dark or auto theme set in Claude Code follows Headquarter; colour-blind,
  ANSI and custom ones are kept). The Catppuccin Latte, Solarized Light and Gruvbox Light
  templates get a sidebar set apart from the terminal and readable muted, needs-you and accent
  colours.
- Every line in the terminal stays readable. Text an agent draws too faint for the background
  is darkened or lightened just enough, in light and dark themes alike. `window.minimum_contrast`
  in the settings file changes it (`1` turns it off).
- Working sessions come first. Inside each group, sessions waiting for you come first, then
  working ones, then the rest. Rows hold still while the pointer is on the sidebar, or your
  finger on the phone's list, and move once you let go.
- The update window's log starts at the top, follows the update, and lets you scroll back
  through every line.
- The phone app's errors read as plain sentences, without a stray "reason=", and say when the
  phone is not connected.

## 0.1.18 (2026-10-28)

- One session, two screens, no more mess. While your phone has a session open, the desktop
  shows "Open on <your phone>" in its place, with Use here (or Enter) to take it back, and the
  sidebar marks the row with a phone. When the desktop takes it back, the phone returns to its
  home and says where the session went. No more half-width columns on the desktop or garbled text
  on the phone.
- Update the phone app and Headquarter together: this version of each needs the other.

## 0.1.17 (2026-10-28)

- A finished look for the phone app. Home has a large title that folds away as you scroll, a
  full-width row for the computer with its connection and Settings beside it, usage as one
  tile per agent, and an Add button that shrinks while you scroll. Pairing walks through three
  numbered steps, and Settings and Add sessions match.
- Get the phone app from your computer. Headquarter ▸ Remote Control… now starts with a QR code:
  scan it with your phone's camera and the newest Headquarter for Android downloads straight
  away. Copy link gives you the same address.
- Quit's question always shows on top, even with Remote Control, Usage or an update notice
  open, and Esc after cancelling goes back to the window you had open.
- The update window takes the keyboard while it is open. Esc closes it, and nothing you type
  there reaches the session behind it.

## 0.1.16 (2026-10-28)

- See what your sessions cost. ⌘U (Ctrl+Shift+U on Linux) opens a Usage popover with the
  CPU and memory of Headquarter and the five busiest sessions, counting every process an
  agent started. Show all, or Window ▸ Usage, lists every session, sortable by CPU or
  memory. It measures only while it is open.
- Every shortcut in one place. ⌘/ (Ctrl+Shift+/ on Linux), or Headquarter ▸ Keyboard
  Shortcuts…, lists the keys the app uses, by area, and filters as you type.
- Find forgotten sessions. New session shows how many sessions each folder holds, and
  starting in a folder with past conversations not in your sidebar offers them first:
  Continue one, start a new session, or tick "Don't ask again for these".
- Quit asks how. ⌘Q, Quit and the window's close button offer Quit, which stops your
  sessions and resumes them when you open Headquarter again, or Keep Running, which
  leaves them working as before.
- A cleaner session screen on the phone: the terminal edge to edge, a key grid with a
  tall ⏎, a text box that grows as you type, and a Live button when you scroll back.
  Scrolling output draws about six times faster on our test phone.
- Coming back to a session no longer leaves its screen garbled until you resize the
  window.
- Claude Code sessions stay on their own conversation. A conversation Claude Code carries
  on under a new id is followed, and one still running in Claude Code's background offers
  Bring into Headquarter instead of resuming a second copy.
- A hidden background Claude Code session no longer makes one of yours read "needs you".
- The context meter in the session header fills to the percentage it reports.
- Update the phone app with the computer: a 0.1.15 phone says the app is too old for a
  0.1.16 computer.

## 0.1.15 (2026-10-27)

- "working" is easier to spot. The word now shows in the accent colour with three dots
  stepping beside it, instead of a fade that was easy to miss. It also costs less: with
  50 sessions working, the app and its host went from 16.9% to 10.7% CPU on our
  benchmark (`docs/benchmark.md`).
- A roomier header over the terminal: a taller bar, a larger session title and a
  separator before the folder.
- The update page sits in a centred column on a wide window, with the installed and new
  versions side by side and the buttons in a bar at the bottom.

## 0.1.14 (2026-10-27)

- Remote control. Pair a phone from Headquarter ▸ Remote Control… (or `hq remote pair`)
  and your sessions follow you: needs-you, working and unread, at home or away. The
  computer and the phone talk end to end encrypted (iroh), through n0's relays when they
  are on different networks. It stays off until you turn it on, a phone reaches only what
  an allow-list lets through, and the same window removes a phone at once.
- Headquarter for Android. Your sidebar on the phone, who needs you first, and a terminal
  you can type into at the phone's width, with a key row for prompts (1, 2, 3, Esc, the
  arrows, ⏎), the session's shell, Resume and Add sessions. It connects only while it is
  on screen and keeps no session content. Get `headquarter-android.apk` from this release
  (Android 10 or later), and the README says how.
- `hq remote` turns remote control on and off, pairs a phone, and lists or removes phones.
- agy no longer shows "needs you" after a turn that leaves an artifact to review. The
  review is optional, so the session shows as finished and unread.

## 0.1.14-rc.1 (2026-10-26)

- A release candidate that checks the new Android release job: this release carries a signed
  `headquarter-android.apk` and its checksum. The full notes come with 0.1.14.

## 0.1.13 (2026-10-26)

- Watch an update happen. A log under the steps shows the installer's checksum, each
  download and its check, what was installed where, and the restart.
- The steps only move forward. Download no longer jumps back after Verify: the app's
  check of the installer was shown as Verify before the installer started its own
  downloads.
- Both live in the app you update from, so you will see them on the update after this
  one.

## 0.1.12 (2026-10-26)

- Links open with a click. Hover a web address in an agent or the shell panel and it
  underlines; click and it opens in your browser, even when the agent wrapped it over
  several lines. Only http and https links open.
- Copying a wrapped line from a long Claude Code session now gives you one clean
  line. After a session had printed a lot, Headquarter forgot it was in fullscreen, so
  drags, clicks, the mouse wheel and multi-line pastes stopped going to Claude Code.
- Working in a session's shell panel counts as watching it: no unread flag and no
  notification for the session you are in.
- "working" and "starting" in the sidebar now line up on the right with the other rows'
  status glyphs.
- See what's new before you update. The pill now reads "Update Headquarter v0.1.12",
  and clicking it lists the changes in every release since your installed version.
- Restart with the Update pill: the new host brings the session fixes, and your
  sessions start again on their own.

## 0.1.11 (2026-10-26)

- Shift+Tab now reaches your agent, so you can cycle Claude Code between accept edits,
  plan mode and default. Until now it jumped around the sessions list instead. Elsewhere in
  the window, Tab still moves between controls.

## 0.1.10 (2026-10-24)

- Restarting for an update no longer ends with "cannot reach the Headquarter host". The
  old background host takes a moment to end your agents before it exits, and the new
  one now waits for it instead of giving up.
- Coming from 0.1.9: use the Update pill. The restart that brings you to 0.1.10 already
  starts the new host, which carries this fix.

## 0.1.9 (2026-10-24)

- Quit to save memory, not your place. `/exit` an agent and its memory goes back to your
  Mac (a Claude Code session holds 270-720 MB), but the session stays in the sidebar,
  dimmed with a moon. Open it and press Resume Session to carry on where it was. The ✕
  still closes a session for good, and asks before removing an inactive one.
- Sessions come back by themselves. After a reboot, a crash or `hq stop`, whatever was
  running starts again on its conversation, the session you were looking at first, the
  rest one at a time while they breathe "starting". Inactive sessions stay asleep.
  The "N sessions were running" note and `hq resume --interrupted` are gone.
- A session that can't start (its folder was deleted, say) stays inactive, says why,
  and tells you once with a notification. With its folder gone, the pane offers Remove
  from Sidebar instead of a Resume that could only fail.
- A Claude Code session you opened but never typed in now resumes as the empty
  conversation it was, instead of failing.
- Updates from inside the app. A new release shows as an "Update" pill at the bottom of
  the sidebar (or choose Headquarter > Check for Updates…). One click downloads it,
  checks the installer against the checksum GitHub publishes, installs it and restarts
  Headquarter, asking first if a session is busy, and your running sessions come back.
  `[updates] check = false` turns the automatic checks off.
- `hq ls` says "inactive" and "starting".
- Coming from 0.1.8: install this one with the install line, since 0.1.8 cannot update
  itself. Then open Headquarter and press "Restart to finish update" in the sidebar:
  the old background host stops, and the sessions it ran start again on the new one.

## 0.1.8 (2026-10-24)

- A shell beside every agent. Cmd-T (Ctrl-Shift-T on Linux) opens a terminal under the
  session, in its folder, without touching the sidebar. Drag the line between them to
  share the room. The shell keeps running while you look at other sessions, and ends
  when you press Cmd-T again, type `exit`, or close the session. Plain Ctrl-T still goes
  to the agent.
- The shell runs in Headquarter's background host, which an update doesn't restart. If
  your host was already running before the update, the panel reports an error until
  the host restarts (`hq stop`, which also ends your sessions, then reopen the app).

## 0.1.7 (2026-10-24)

- A Claude Code session running a background command shows "working" again until the
  command finishes. Claude Code 2.1.310 started calling that state "shell", which
  Headquarter didn't recognise, so the session looked idle.

## 0.1.6 (2026-10-24)

- Your clipboard stays yours. Opening a session no longer swaps it for that session's
  old selection: Claude Code re-sends its last selection whenever it redraws, and
  Headquarter now only takes an agent's copy right after you dragged, clicked or typed
  in that session.

## 0.1.5 (2026-10-24)

- Notifications say which session they're about: the title is what the sidebar shows,
  such as "Fixing Unresponsive Docker Daemon", instead of an id like "claude-e0c6f139".
- Usage details keep every window name on one line, including agy's per-model windows
  ("week · Gemini") next to "reset since this reading".

## 0.1.4 (2026-10-23)

- Select and copy like you mean it. Drag over any agent's output and it lands on your
  clipboard when you let go, with a "Copied" note to say so. Double-click takes a word,
  triple-click a line. Copies come out tidy: no trailing spaces, no shared left margin,
  no blank lines at the ends.
- Claude Code's full-screen view gets the drag itself, so it scrolls through its own
  history and copies. Copies an agent makes now reach your clipboard. Hold Shift to
  select in Headquarter instead.
- Dragging keeps going outside the pane and scrolls back through the output past the
  top or bottom. A drag back to the left edge now takes the first column too.
- Selected text stays readable: themes that set a selection text colour, like
  Catppuccin, now get it.

## 0.1.3 (2026-10-23)

- Drag a screenshot onto a session and the agent gets it: dropped files are typed as
  their paths, escaped like Terminal.app does, so Claude Code attaches images just as it
  does in Alacritty.
- Groups have colours. Each header gets a dot and a stronger title, and its sessions sit
  beside a thin line of the same colour. New groups pick a soft colour on their own;
  click the dot to choose another.
- A session still running in another terminal shows just "ext" and its age. Its status,
  "Needs you" and notifications come back once it runs in Headquarter.
- Settings copied from Alacritty now look like Alacritty: a font style the font doesn't
  have (such as bold "Heavy" in JetBrains Mono) falls back to your normal face instead
  of the nearest heavy one, and lines are spaced by the font itself.

## 0.1.2 (2026-10-23)

- Add sessions: a session still running in another terminal can now be added. It
  shows as "ext" with its live status; close it there and the pane says "Closed in the
  other terminal." with an Open here button, so you continue it in Headquarter without
  a round trip. Headquarter still never touches the other terminal's process.
- Add sessions keeps up with agents in other terminals: no more greyed "claude pid N"
  rows next to the same session, and a newly started one appears without reopening the
  app. Tags and ages line up.
- Linux: the running window shows the Headquarter icon in the dock, taskbar and window
  switcher.

## 0.1.1 (2026-10-23)

- First run: setup lists only the agents Headquarter hosts, with their versions and
  install links, lets you pick a theme with a live preview, and ends with the three
  shortcuts you need.
- While the host starts or sessions load, the agents' marks light up in turn instead of
  an empty window.
- Usage: each agent's ring now shows both windows, 5 hours inside and the week outside,
  and turns red from 80%. The line under the rings names the one agent near its limit,
  or says how many are. Refresh keeps the details open until the new numbers arrive.
- agy's usage, read with agy's own `/usage`, one window per pool of models.
- Add sessions:
  - sessions running in another terminal are tagged and cannot be added;
  - it offers only conversations you started that the agent still keeps, and whose
    folder still exists;
  - untitled conversations read "Untitled conversation" with their short id;
  - a ⋯ menu removes a past conversation: Claude Code's to the Trash, Codex's with its
    own archive or delete, with Undo.
- Fixes: agents start with their own runtime on `PATH` (Codex from Homebrew); the folder
  search no longer makes macOS ask for Music or Photos; idle sessions in other terminals
  are flagged at once; past conversations show their titles; an agy session in another
  terminal no longer shows twice; a closed session no longer comes back after a restart;
  usage problems are worded from the agent's side.

## 0.1.0 (2026-10-22)

The first release.

- Host every Claude Code, Codex and Antigravity (`agy`) session in one app. Sessions
  keep running when the window closes, and `hq` drives the same host from any terminal.
- Status for every session from the agents' own reports: working, needs you, done but
  not read, idle and not running.
- A sidebar with your own groups, a "Needs you" section, an icon rail, and keyboard
  navigation.
- Agents running in other terminals, listed beside your own sessions (read-only).
- Past conversations imported, so you can open them again.
- Usage for Claude Code and Codex in the footer, with reset times.
- Session restore: the window, the session you were viewing, and a prompt to resume
  sessions a crash interrupted.
- Themes, including your Alacritty settings and colours.
- A one-line installer for macOS and Linux, a macOS app with Headquarter, Edit and
  Window menus, and an app icon.
