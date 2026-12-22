<p align="center">
  <img src="assets/icon/png/256.png" width="128" height="128" alt="Headquarter's icon: an H whose crossbar is a terminal cursor, with an amber dot on its corner">
</p>

<h1 align="center">Headquarter</h1>

<p align="center"><b>Every coding agent you run, in one place, and the one that needs you on top.</b></p>

<p align="center">
  <a href="#install">Install</a> ·
  <a href="#what-you-get">What you get</a> ·
  <a href="#how-light-is-it">How light is it</a> ·
  <a href="#settings">Settings</a> ·
  <a href="CHANGELOG.md">Changelog</a>
</p>

---

Six terminal windows. Claude Code in one, Codex in two, agy somewhere behind the
browser. One of them has been waiting for your "yes" for twenty minutes. Which one?

**Headquarter is a terminal built for coding agents.** It runs Claude Code, Codex and
Antigravity (`agy`) exactly as they run in your terminal. It keeps every session in
one sidebar and tells you, at a glance, which agents are working, which need you, and
which finished while you were away.

<table>
  <tr>
    <td><img src="docs/screenshots/needs-you.png" alt="Headquarter with pricing-page open: the agent asks permission to run a command, and the sidebar pins it under Needs you above the Launch and Backend groups"></td>
    <td><img src="docs/screenshots/working.png" alt="Headquarter with landing-hero open while its tests run; the sidebar marks it and auth-refresh as working"></td>
  </tr>
  <tr>
    <td align="center">An agent asks for permission: it goes to the top.</td>
    <td align="center">Two at work, one waiting, two done.</td>
  </tr>
</table>

<sub>Real captures of the app, with made-up sessions from a stand-in agent.</sub>

## What you get

- **One window, every session.** Each agent keeps its own interface, keys and
  questions, unchanged. Plain Ctrl keys always go to the agent.
- **Status you can trust.** Working, needs you (with the reason), done but not read
  yet, idle, and not running. It comes from the agents' own reports, not from guessing
  at the screen.
- **"Needs you" on top.** Sessions waiting for you are pinned above everything, and
  Cmd-J jumps to the next one.
- **A tap on the shoulder.** Working in another app? A notification tells you when a
  session needs you or has replied, and one click takes you straight to it.
- **A shell beside every agent.** Cmd-T opens a terminal under the session, in its
  folder, for the `git status` you were about to switch windows for. It waits while
  you look at other sessions; Cmd-T again puts it away.
- **Your groups, your order.** Drag sessions into groups you make; the rest sit under
  Ungrouped. Collapse it all into an icon rail when you want the room.
- **An office, for fun.** Cmd-3 shows your sessions as people in a pixel-art office, a
  room per group: working at their desks, waiting in your office, or off to the lounge.
  Click someone to open their session.
- **Sessions that outlive the window.** A small background host owns your sessions:
  close the app, and they keep working. After a reboot or a crash, what was running
  starts again by itself, the session you were looking at first.
- **Quit to save memory, not your place.** `/exit` an agent and its memory goes back to
  your Mac, but the session stays in the sidebar, dimmed with a moon. Resume Session
  picks the conversation up where it was.
- **Agents in other terminals, too.** Sessions you started elsewhere show up beside
  yours, marked external, so nothing hides from you.
- **Your history, one click away.** Past Claude Code, Codex and agy conversations are
  listed with their titles, ready to resume.
- **Usage at a glance.** A ring per agent shows how much of your Claude Code and Codex
  limits you have used, and when they reset.
- **Your look.** Light and dark themes, a theme creator, or paste your Alacritty
  settings and keep the look you already have.
- **Hands off your config.** Headquarter never edits your agents' configuration or
  history, and never stores your prompts or their output.

## Install

Headquarter comes in two parts. The **host** runs your agents' sessions and keeps them
going; the **app** shows them and lets you type into them. Put both on one computer, or
the host on a server and the app on every laptop and PC you carry.

| You want | Install |
| --- | --- |
| Everything on this Mac or Linux machine | [Full](#full-install) |
| A server that keeps sessions running, no screen needed | [Host only](#host-only-servers) |
| A laptop or a Windows PC that drives a host elsewhere | [App only](#app-only) |

### Full install

```bash
curl -fsSL https://github.com/alfonsusenrico/headquarter/releases/latest/download/install.sh | sh
```

What the installer does:

1. Picks the build for your system and checks every download against its SHA-256.
   On a mismatch it stops before changing anything.
2. Puts `hq` and `headquarter` in `~/.local/bin`, without `sudo`, and tells you how to
   add that folder to your `PATH` if it is missing.
3. On macOS, adds `Headquarter.app` to `~/Applications`, signed with a certificate the
   installer makes on your Mac and keeps in a keychain file of its own, never your login
   keychain. Open it from Spotlight or the Dock. On Linux, adds `headquarter-app` and an
   entry in your application menu, and names any system library the app still needs.

Want to read it first? Download `install.sh` from the latest release, read it, then
run `sh install.sh`. To install a particular version, set `HQ_VERSION=0.1.0`.

### Host only (servers)

```bash
curl -fsSL https://github.com/alfonsusenrico/headquarter/releases/latest/download/install.sh | sh -s -- --host-only
```

Copy that line into an SSH session on the server. It installs `hq` and keeps the host
running as a user service, so your sessions carry on with nobody watching:

- **Linux:** the systemd user service `headquarter-host`. To keep it running while nobody
  is logged in, the installer turns on lingering; if the system asks for an administrator,
  run `sudo loginctl enable-linger $USER` once. Without systemd (some containers), it says
  how to start `hq daemon` instead.
- **macOS:** a LaunchAgent, which runs while you are logged in.

Then pair your app with it: run `hq remote pair` on the server and paste the code it
prints into **Connect to a Host** in the app. Stop the host for good with
`systemctl --user stop headquarter-host` on Linux.

### App only

```bash
curl -fsSL https://github.com/alfonsusenrico/headquarter/releases/latest/download/install.sh | sh -s -- --app-only
```

On macOS and Linux this installs the app alone; on Windows, use the
[setup](#on-windows-alpha). With no host on the computer, the app opens **Connect to a Host**
and shows the hosts you pair with. Prefer the archives? Each release has them:

| Platform | Host | App |
| --- | --- | --- |
| macOS, Apple silicon | `hq-cli-aarch64-apple-darwin.tar.gz` | `hq-app-aarch64-apple-darwin.tar.gz` |
| macOS, Intel | `hq-cli-x86_64-apple-darwin.tar.gz` | `hq-app-x86_64-apple-darwin.tar.gz` |
| Linux, arm64 | `hq-cli-aarch64-unknown-linux-gnu.tar.gz` | `hq-app-aarch64-unknown-linux-gnu.tar.gz` |
| Linux, x86-64 | `hq-cli-x86_64-unknown-linux-gnu.tar.gz` | `hq-app-x86_64-unknown-linux-gnu.tar.gz` |
| Windows, x86-64 | none: no host on Windows | `headquarter-setup-x86_64.exe` (a setup, below) |

### Changing, updating, removing

Run the line again with `--host-only`, `--app-only` or `--full` to change what is
installed; the part you no longer want is removed. Without an option it keeps what you
chose last.

**Update** from the app: when a new release is out, an "Update" pill appears at the
bottom of the sidebar (or choose Headquarter > Check for Updates…). One click downloads
it, checks the installer against the checksum GitHub publishes, installs the same parts,
and restarts Headquarter, waiting first if you'd rather not interrupt a busy session.
Your running sessions start again on their conversations. **A server** updates by running
its line again; the host keeps its version until it restarts, so run `hq stop` when you
are ready (the service starts the new one, and sessions resume).

**Pre-releases** such as `0.2.0-alpha.1` are never offered as updates. To try one, use
that release's own installer:

```bash
curl -fsSL https://github.com/alfonsusenrico/headquarter/releases/download/v0.2.0-alpha.1/install.sh | HQ_VERSION=0.2.0-alpha.1 sh
```

**Uninstall** with:

```bash
curl -fsSL https://github.com/alfonsusenrico/headquarter/releases/latest/download/install.sh | sh -s -- --uninstall
```

It removes exactly what it installed, that certificate and the host's service included,
and keeps your settings and sessions in `~/.config/headquarter` and
`~/.local/share/headquarter`.

**Supported:**
- macOS 13 or later, on Apple silicon and Intel.
- Linux on x86-64 and arm64, WSL included.
- Windows 10 and 11 on x86-64: the desktop app only, as a client of a host elsewhere (alpha, below).

**About signing:** the macOS app is not signed with an Apple Developer ID yet, only with
the certificate made on your Mac. Installed with the line above, it opens without a
warning, because macOS only checks apps downloaded by a browser. If you ever see "Headquarter can't be opened", run:

```bash
xattr -dr com.apple.quarantine ~/Applications/Headquarter.app
```

Then open the app with the agents you already use: Headquarter finds Claude Code, Codex
and agy where your terminal finds them, and a short first-run setup asks which to use
and how the app should look.

### On your phone

Headquarter for Android follows your sessions from the couch: the sidebar, who needs you,
and a terminal you can type into, at your phone's width. It needs Android 10 or later.

1. On the phone, download
   [`headquarter-android.apk`](https://github.com/alfonsusenrico/headquarter/releases/latest/download/headquarter-android.apk)
   and open it. Android asks once to let your browser install apps.
2. On the computer, choose Headquarter ▸ Remote Control… ▸ Pair a Phone (or run
   `hq remote pair`), and point the app's camera at the code.

Want to check the file first? Its SHA-256 is in `headquarter-android.apk.sha256` beside it
on the release page. The app connects only while it is on screen and keeps no session content
on the phone. Remote control runs only while a phone is paired: remove the last one and the
computer stops listening. When a newer release is out it says so, and installing the new APK over it keeps
your paired computers.

### On Windows (alpha)

The desktop app runs on Windows as a client: it shows and drives the sessions of a
Headquarter host on your Mac, a Linux machine or a server, and the agents keep running there.
Windows runs no host of its own.

1. From the [releases page](https://github.com/alfonsusenrico/headquarter/releases), download
   `headquarter-setup-x86_64.exe` and run it.
2. The setup is not signed yet, so Windows SmartScreen says it protected your PC. Choose
   **More info**, then **Run anyway**.
3. The setup installs Headquarter for you alone, with no administrator prompt, into
   `%LOCALAPPDATA%\Programs\Headquarter`, and adds it to the Start menu (and, if you tick
   it, the desktop).
4. On the host, show a pairing code (Remote Control… on a Mac, or `hq remote pair` on a
   server) and paste it into Connect to a Host, which the app opens on its first launch.

The app keeps its settings, key and paired hosts in `%APPDATA%\Headquarter`. When a newer
release is out it says so, with a link to its page: run the new setup over the old one, and
it closes the app and updates it in place. Remove Headquarter in Settings ▸ Apps: your
settings and paired hosts stay in `%APPDATA%\Headquarter` until you delete that folder.

## How light is it

Short answer: lighter than a terminal window per agent, once you run a few.

Measured on an Apple silicon Mac against Alacritty with one window per session, the
median of three rounds. The full numbers are in [`docs/benchmark.md`](docs/benchmark.md).

| Sessions | Headquarter memory | Alacritty memory |
|---|---|---|
| 1 working | 177 MB | 184 MB |
| 10 working | 173 MB | 1.2 GB |
| 50 working | 170 MB | 6.3 GB |

- **Memory stays flat.** Headquarter uses about the same memory for 1 session or 50.
  A window per session adds up; your RAM has better things to do.
- **CPU wins once a few agents work.** It draws only the session you are looking at,
  so ten working Claude Code sessions cost about what one does: 4.4% of a core, against
  Alacritty's 16.9%. It is ahead from three busy Claude Code or Codex sessions, and from
  ten for agy.
- **One session? Alacritty is lighter, honestly.** A single working session costs 5 to
  12% of a core here, against 3 to 12% for one Alacritty window. At idle, Headquarter
  uses under 1% of one core; Alacritty uses about none.
- **And working just got cheaper.** The sidebar's working dots step 4 times a second
  instead of fading 12 times. With a simulated agent working, that is a quarter to a
  third less CPU: 9.1% to 6.8% for one session, 16.9% to 10.7% for fifty
  ([before and after](docs/benchmark.md#the-working-status-before-and-after-2026-10-27)).

But you did not install a terminal for agents to run one agent.

## From the command line

Everything in the app also works from any terminal:

```bash
hq new claude                 # start Claude Code here and attach to it
hq new codex --cwd ~/app -d   # start Codex in ~/app without attaching
hq ls                         # your sidebar: sessions needing you first
hq ls --all                   # every session, including your agent history
hq attach landing-hero        # attach by name or id prefix; detach with Ctrl-\ then d
hq resume claude-1            # resume an inactive session's conversation
hq usage                      # each agent's usage and reset times
hq agents                     # the agent CLIs found on this machine
hq agents --check             # check each agent still works with Headquarter (no prompt sent)
hq stop                       # end every session and the background host
```

`headquarter` is the same command under a longer name; `hq --help` lists the rest.

## Keys

| macOS | Linux | Does |
| --- | --- | --- |
| Cmd-N | Ctrl-Shift-N | Start a session |
| Cmd-O | Ctrl-Shift-O | Add sessions to the sidebar |
| Cmd-J | Ctrl-Shift-J | Show the next session that needs you |
| Cmd-1 / Cmd-2 | Ctrl-Shift-1 / 2 | Move to the sidebar / the terminal |
| Cmd-3 | Ctrl-Shift-3 | Show the office, or go back |
| Cmd-T | Ctrl-Shift-T | Open or close the session's shell |
| Cmd-B | Ctrl-Shift-B | Switch between the sidebar and the icon rail |
| Cmd-G | Ctrl-Shift-G | Themes |
| Cmd-C / Cmd-V | Ctrl-Shift-C / V | Copy, paste |

Plain Ctrl keys always go to the agent.

## Settings

Optional: `~/.config/headquarter/config.toml`. First-run setup writes it for you, and
`headquarter-app --setup` runs setup again without touching your other settings.

```toml
[agents.codex]
path = "/opt/homebrew/bin/codex"   # use this executable

[agents.agy]
enabled = false                # hide agy

[notifications]
needs_you = true               # a session needs you
replied = false                # a session finished its turn

[updates]
check = true                   # look for a new release at start and every 6 hours
```

Notifications show while the app is open and you are not already looking at that
session. On macOS they need the installed `Headquarter.app`, and macOS asks once for
permission.

The app reads its look and keys with Alacritty's names, so you can paste your
Alacritty settings in:

```toml
[general]
import = ["~/.config/alacritty/themes/catppuccin_mocha.toml"]   # colours only

[window]
opacity = 0.7
blur = true
decorations = "Buttonless"     # Full, Buttonless, or None
option_as_alt = "Both"

[font]
size = 14
normal = { family = "JetBrainsMono Nerd Font", style = "Medium" }

[[keyboard.bindings]]
key = "Return"
mods = "Shift"
chars = "\u001B\r"            # Shift+Enter for a new line in Claude Code
```

Mistakes are reported with the file and line, Alacritty settings Headquarter does not
offer are named rather than ignored, and changes apply without a restart.

## Building from source

Rust via rustup (the version is pinned in `rust-toolchain.toml`) and the OpenSpec CLI
for spec checks.

```bash
cargo build --release          # target/release/hq, headquarter and headquarter-app
./scripts/check                # format, lint, tests, dependency policy, specs
```

Plan for about 4 GB in `target/`. On macOS the default build compiles its shaders at
startup, so Xcode is not needed. On Linux, install the windowing and font headers first
(Debian and Ubuntu names):

```bash
sudo apt-get install libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libxcb1-dev \
  libx11-xcb-dev libfontconfig-dev libfreetype-dev libvulkan-dev
```

## Roadmap

- A signed and notarized macOS app.

## Licence

MIT or Apache-2.0, at your option ([LICENSE-MIT](LICENSE-MIT),
[LICENSE-APACHE](LICENSE-APACHE)). The bundled theme templates keep their own
licences: [`crates/hq-app/themes/NOTICE.md`](crates/hq-app/themes/NOTICE.md).
