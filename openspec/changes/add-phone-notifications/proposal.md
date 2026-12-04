# Phone notifications when the phone was the last device used

Status: approved by the owner on 2026-12-04 (Option (a) foreground service + all recommended defaults).

## Why

The owner uses Headquarter on both desktop and phone, often stepping away from the computer after checking or answering an agent on the phone. Today, the Android app cancels its watcher on `onStop` and disconnects 30 seconds later (`Core.kt`), so no alerts arrive while the phone is backgrounded or locked. Conversely, notifying the phone unconditionally while the owner is actively working at their desktop would duplicate every desktop notification.

## Expected Outcome

- When the phone was the last device the owner used to interact with Headquarter, and the owner backgrounds the app or locks the phone, the phone delivers the same notification events as the desktop (`needs you`, settled `replied`, and host start failures) with the same privacy rules.
- The moment the owner interacts with Headquarter on any desktop (local Mac/Linux or paired Windows/remote desktop), phone notifications stop automatically until the owner next interacts on the phone.
- Tapping a phone notification opens Headquarter directly to that session (after App Lock unlock when enabled), and resolving or reading the session elsewhere dismisses the stale notification.
- Notification text carries no prompt text, model output, or folder beyond what the desktop shows, and the phone still persists zero session content.

## What Changes

- **Host (`hq-daemon`)**: Tracks the single last-active device per host using unique device identity and kind (`Local`, paired `Desktop`, or paired `Phone` by `endpoint_id`), updated only on intentional owner interaction and never on automatic reconnect/background traffic. Broadcasts active-device ownership changes to connected clients so the phone knows immediately when to keep watching or stand down.
- **Protocol (`hq-protocol`)**: **BREAKING** protocol bump (`16` -> `17`; host, desktop, and phone release together, as in prior protocol bumps). Adds an explicit interaction signal (`Request::Interact {}`), an active-device status notification (`Response::LastDevice { here: bool }`), and extends internal gateway device tagging to pass unique `endpoint_id` + `DeviceKind` instead of display name alone. Moves pure notification decision logic (`Notice`, `PendingReplies`, `start_failures`) from `hq-app` into `hq-protocol` so desktop and phone share one tested rule set (also aligning `agy` `review` suppression with `agent-status/spec.md`).
- **Desktop (`hq-app`)**: Sends `Request::Interact {}` on intentional UI interaction (clicking/typing/scrolling in the focused window) so returning to an already-open desktop session immediately suppresses the phone.
- **Phone core & Android app (`hq-mobile`, `mobile/android`)**: Evaluates notifications via shared `hq-protocol` rules; keeps the selected computer's link open in the background via the chosen delivery mechanism (recommended: Option (a), an Android `remoteMessaging` foreground service that runs only while this phone is the host's last device used and stops automatically when desktop takes over); respects Android 13+ `POST_NOTIFICATIONS`, Do Not Disturb, and App Lock lock-screen redaction; adds notification settings toggles; opens the notified session on tap and dismisses cleared alerts.

## Non-goals

- Notifying the phone when a desktop (local or paired remote) was the last device used.
- Silencing desktop notifications when the phone was the last device used (desktop keeps its existing focus-only suppression unless the owner asks otherwise).
- Watching multiple paired computers simultaneously in the background on Android (v1 watches the currently selected computer, matching `hq-mobile`'s single-link model; multi-computer background watching is a separate follow-up).
- Running or operating a central Headquarter push relay server (unless the owner explicitly selects Option (b) FCM or Option (c) with FCM and approves the hosting/cost trade-off).
- Persisting session titles, transcripts, or notification history to disk on the phone.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `notifications`: extends desktop notification rules to the Android phone gated by last-device-used, adds tap-to-open and clear-when-resolved behaviour, and aligns `agy` `review` suppression.
- `android-app`: updates the background connection requirement so the app keeps its link open in the background only while this phone is the last device used and notifications are enabled; adds Android 13+ notification permission, channels, Do Not Disturb, lock-screen redaction, and notification toggles.
- `remote-control`: adds host-side last-device-used tracking by unique device identity and kind, adds `Request::Interact {}` to the phone and desktop allow-lists, and pushes `Response::LastDevice` to paired devices.

No new project capability in `AGENTS.md` (unless Option (b) FCM introduces a hosted push backend, which would require explicit approval and hosting decisions). Existing `database` and `deployed` standards apply; no agent CLI configuration files or agent wire formats change.

## Impact

- Crates: `crates/hq-protocol` (protocol 17, shared `notifications` module), `crates/hq-daemon` (`host/mod.rs`, `host/remote.rs`), `crates/hq-client` (`FeedControl`), `crates/hq-app` (`notifications.rs`, `workspace.rs`), `crates/hq-mobile` (`lib.rs`, `link.rs`, notification queue/state), `mobile/android/` (`AndroidManifest.xml`, `Core.kt`, new foreground alert service & notification helper, `MainActivity.kt`, `Settings.kt`, `SettingsScreen.kt`).
- No SQLite migration required if `last_device` is held in host memory (defaults to local/desktop on host start).
- Target platforms & agent CLIs: Android API 29–37 (`targetSdk = 37`, verified on owner's Android phone over mobile data), macOS/Linux host, macOS/Windows desktop; consumes existing host status signals from Claude Code (`2.1.334`), Codex, and Antigravity (`agy`) with no agent-specific parser changes.
