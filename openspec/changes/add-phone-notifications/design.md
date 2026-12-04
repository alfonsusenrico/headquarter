# Design: last-device phone notifications

## Context

- Desktop notifications (`openspec/specs/notifications/spec.md`, `crates/hq-app/src/notifications.rs`) fire for sidebar hosted sessions (`in_sidebar && external.is_none()`) on:
  1. `NeedsYou` transition (immediate, if `needs_you` enabled; never on initial list),
  2. `DoneUnread` settled for 10 s with no active `Beside::Background` (if `replied` enabled; audit also found `agent-status/spec.md:172` requires `agy` `review` not to notify),
  3. Host `start_error` once per failure timestamp.
- Today, Android (`mobile/android/.../Core.kt:79-95`) cancels `watcher` in `onStop` and disconnects `Phone` 30 s later; `mobile/android/app/build.gradle.kts` has zero Google Play Services, zero FCM, zero WorkManager, `minSdk = 29`, `targetSdk = 37`, and backups disabled.
- Today, the host's remote gateway (`crates/hq-daemon/src/host/remote.rs:929-936`) passes only `Request::Device { name }` to `Host::serve()`, losing the device's unique `endpoint_id` and `DeviceKind` (`Phone` vs `Desktop`).
- The owner uses a Mac host, a paired Windows desktop (`PC`), and an Android phone (`TECNO CN7c`, plus realme dev phone) on mobile data over n0's relays.

## Goals and non-goals

Goals: deliver desktop-equivalent notifications on a backgrounded or locked phone when and only when that phone was the last Headquarter device used; silence the phone immediately when desktop is used; preserve Headquarter's zero-third-party, zero-persisted-content, free-first guarantees. Non-goals: in `proposal.md`.

## Delivery options (owner choice required before building)

| Dimension | **(a) Android foreground service (Recommended)** | **(b) Push service (FCM opaque wake-up tickle)** | **(c) Hybrid (Foreground service + optional push wake-up)** |
| --- | --- | --- | --- |
| **Mechanism** | Android `remoteMessaging` foreground service keeps the encrypted iroh QUIC link open **only while this phone is the host's last-used device**, with `Visible { visible: false }`. Stops itself immediately when desktop takes over. | Host triggers a push wake-up via a central Headquarter push relay -> Google FCM -> `FirebaseMessagingService` wakes app -> dials host via iroh -> fetches event -> posts local notification. | Runs Option (a) immediately after leaving the app (e.g., for 30–60 min), then drops the socket and relies on push wake-up (either user-configured UnifiedPush/ntfy webhook or FCM) for multi-hour deep Doze. |
| **Persistent notification** | Silent low-priority status line (`Watching <computer>`) **only while phone is the last device used**; disappears automatically when desktop is used. | None. | Silent status line during the active window, then none. |
| **Locked / deep Doze reliability** | Immediate right after locking. In deep Doze (>30–60 min motionless) or aggressive OEM power managers (TECNO HiOS / Realme UI), network packets can be delayed until Doze maintenance windows unless the user grants "Unrestricted" battery optimization (allowed for sideloaded GitHub APKs; Settings links directly to it). | Highest wake reliability in multi-hour deep Doze (FCM high-priority wakes Doze). | High for both short walks away and multi-hour deep Doze. |
| **Battery impact** | Modest while active (~1–3%/h from QUIC keepalive on cellular), **0% whenever desktop is in use** because the service stops automatically. | Minimal idle battery (shared Google Play Services channel). | Low after idle timeout; modest during active window. |
| **Third-party & infra cost** | **Zero third-party services, zero Play Services, zero central server.** Fits `default:free-first` and P2P architecture directly. | **Requires Google Play Services** (`firebase-messaging`, breaks de-Googled phones) **AND a central push-relay server** operated by the owner (an open-source `hq` binary cannot embed a Firebase service-account private key) — adds server ops, availability dependency, and Google metadata visibility. | Two delivery engines to build & test. If FCM: inherits all Option (b) server/Play Services drawbacks. If UnifiedPush/`ntfy`: zero Headquarter server and zero Play Services, but user must install/configure a distributor app (e.g. `ntfy`). |
| **Privacy (`AGENTS.md`)** | Titles and event details travel **end-to-end encrypted over iroh QUIC only**; nothing touches Google or any server. | Must send opaque empty wake-up tickles only (sending titles via FCM would expose prompt-derived titles to Google); still leaks host/phone timing metadata to Google & the push relay. | Same as (a) during active window; same as chosen push provider (UnifiedPush/ntfy or FCM) after timeout. |
| **Latency & complexity** | Lowest latency (instant over open stream) and smallest, cleanest code change; also enables instant dismissal when read on desktop. | +1–5 s cold iroh reconnect per alert; fails if host/relay handshake misses FCM's brief wake budget; highest infra complexity. | Highest client + host code complexity (two state machines). |

### Recommendation

**Recommend Option (a): Android foreground service scoped strictly to "last device used"**, paired with an optional Settings shortcut to exempt Headquarter from Android battery optimization (for TECNO/realme Doze reliability) and a Phase 1 real-device Doze test before finalizing.

Why Option (a) fits Headquarter best:
1. **The "last device used" rule eliminates the main drawback of a foreground service**: the service does **not** run all day — it only runs when the owner actually walked away from the computer after using Headquarter on the phone, and it **tears itself down automatically** the second the owner touches Headquarter on their Mac or Windows PC.
2. **Zero infrastructure and zero Play Services**: Headquarter is a public, self-hosted P2P tool; FCM's service-account key requirement cannot live safely inside the open-source `hq` binary without operating a permanent central push relay server.
3. **Strict privacy preservation**: display-only agent titles stay strictly end-to-end encrypted between host and phone, and alerts clear immediately when answered on desktop.
4. **Clean evolution path to Option (c)**: if real-device Doze testing on TECNO/mobile data shows unacceptable delays after >30 min motionless even with battery set to Unrestricted, a user-configured UnifiedPush / self-hosted `ntfy` wake-up webhook can be added later without Play Services or a central Headquarter server.

---

## Decisions (assuming recommended Option (a); revised if owner picks (b) or (c))

### D1. Authoritative "last device used" state on the host

The host (`crates/hq-daemon/src/host/mod.rs`) is the single source of truth for `last_device: DeviceIdentity`:

```rust
enum DeviceIdentity {
    Local,
    Remote { id: String, kind: DeviceKind },
}
```

- **Initial value on host start**: `DeviceIdentity::Local` (so a freshly started host never alerts an idle phone until the owner actually uses the phone). Held in memory only (no SQLite migration needed; survives client reconnects, resets safely to `Local` on host restart).
- **Unique identity from the gateway**: Today `host/remote.rs:929` sends `Request::Device { name }`. Extend the internal gateway-only framing (still refused from external clients in `allowed()`) so `Host::serve()` knows `(endpoint_id, kind, name)` for every remote stream. Both `Local` and `Remote { kind: Desktop }` are desktops and suppress all phones. If two phones are paired, only the phone whose `endpoint_id` matches `last_device` receives alerts.
- **What counts as intentional interaction (updates `last_device` to the acting client)**:
  - Non-report terminal input: `Frame::Input` where `!is_terminal_report(bytes)` (covers typing, keys, and full-screen wheel/arrow scrolling; explicitly excludes automatic DA/CPR/OSC terminal replies).
  - Intentional host requests: `Attach`, `AttachShell`, `Resume`, `BringIn`, `New`, `Seen`, `Add`, `Remove`, `RemoveConversation`, `Rename`, `Close`, `Kill`, `CloseShell`, `Upload`, `RefreshUsage`, all group mutations (`NewGroup`, `RenameGroup`, `DeleteGroup`, `MoveGroup`, `CollapseGroup`, `SetGroupColor`, `SetGroup`), and explicit `Request::Interact {}`. (`Request::Focus {}` is excluded because desktop sends it automatically on OS window activation for PTY resize; phone `focus()` also sends `Interact {}`.)
- **What MUST NOT update `last_device` (excluded automatic/background traffic)**:
  - `Hello`, `Subscribe`, `List`, `Usage` (also used by phone scroll pacing), `FollowDetails` on auto-reconnect, `Visible`, `Resources` polling, `Detach` on disconnect/cleanup, `Resize` triggered by layout reflow, and terminal query replies (`is_terminal_report`).
- **UI-only interaction (`Request::Interact {}`)**:
  - **Desktop (`hq-app`)**: Sends `Request::Interact {}` (throttled, e.g. at most once per 5 s while active) on explicit user input inside the active window (mouse click, scroll wheel, or keystroke in sidebar/terminal/modals) — **not** merely when the OS auto-focuses the window after another app closes (prevents accidental suppression). Returning to an already-attached desktop session and clicking or scrolling immediately suppresses the phone.
  - **Phone (`mobile/android`)**: Opening the unlocked app into foreground and either interacting with Home (tap/scroll/pull) or opening a session sends `Request::Interact {}` (or `Attach`/`Seen`). *Open question Q2 asks whether merely foregrounding the unlocked phone app should claim `last_device` immediately (recommended default: yes on phone foreground, because opening a phone app is always deliberate, whereas desktop requires click/key/scroll).*
- **Host broadcast**: Whenever `last_device` changes (and immediately after `Subscribe`), the host sends each subscribed client `Response::LastDevice { here: bool }`, where `here` is `true` iff that connection's `DeviceIdentity` equals `host.last_device`.

Rejected alternatives:
- Storing `last_device` on the phone: the phone cannot know when the owner resumed working on desktop once disconnected or across multiple desktops (`Mac` + `PC`).
- Matching by display name (`Request::Device { name }`): fails to distinguish paired desktops (`PC`) from phones and collides if two devices share a name.
- Counting `Visible { visible: true }` or `List {}` as interaction: a background desktop window left open on a second monitor or reconnecting after a Wi-Fi blip would steal `last_device` from the phone.

### D2. Shared notification rule engine in `hq-protocol`

Move the pure notification decision engine (`Notice`, `PendingReplies`, `REPLY_QUIET = 10s`, `notice()`, `replied()`, `start_failures()`, `agent_name()`, `asks()`) from `crates/hq-app/src/notifications.rs` into `crates/hq-protocol/src/notifications.rs` (zero GPUI dependency; depends only on `SessionInfo`, `Status`, `NeedsReason`, `sidebar::display_title`, `sidebar::beside`).

- Both desktop (`hq-app`) and phone (`hq-mobile`) evaluate the exact same rules:
  - Sidebar hosted sessions only (`in_sidebar && external.is_none()`).
  - Never retroactive on initial `List` after connect/reconnect.
  - `NeedsYou` fires immediately on transition; `DoneUnread` waits 10 s quiet with no `Beside::Background` **and** no `Beside::Review` (aligning with `openspec/specs/agent-status/spec.md:172`).
  - `start_error` fires once per failure timestamp (`start_failures_told` kept in memory on the phone per connection session, never storing titles or reasons on disk).
  - Suppressed on the phone while `watching` that exact session in the foreground (`state.watching && open.session == id`), and suppressed for **all** sessions whenever `!last_device_here` or notifications are disabled.
- **Clearing resolved notifications**: When a previously notified session leaves `NeedsYou`/`DoneUnread` (e.g. answered or marked `Seen` on another device, or removed from sidebar), `hq-mobile` emits a `PhoneAlert::Clear { session_id }` event so Android cancels the notification cleanly.

Rejected alternatives:
- Duplicating notification logic in Kotlin or separately in `hq-mobile`: guarantees drift between desktop and phone (e.g., 10 s hold, background-work pause, `agy` review, reason phrasing).
- Evaluating and pushing notifications strictly from the host as opaque strings: still works, but `hq-mobile` already receives every `SessionChanged` frame with `SessionInfo` and already has the phone-local `watching` flag and phone-local settings toggles; sharing `hq-protocol::notifications` keeps the wire protocol minimal (`Interact` + `LastDevice`) and preserves the phone's zero-callback pull model (`take_alerts()` drained beside `take_link_log()`).

### D3. Background connection lifecycle on Android (Option (a))

- **Foreground service (`AlertService`)**:
  - Declared in `AndroidManifest.xml` with `android:foregroundServiceType="remoteMessaging"` (uses `FOREGROUND_SERVICE` + `FOREGROUND_SERVICE_REMOTE_MESSAGING` — unlike `dataSync`, `remoteMessaging` has no 6-hour Android 15+ timeout and semantically matches live remote-session messaging) and `android:exported="false"`.
  - Uses a dedicated low-importance silent notification channel (`hq_background_status`, `IMPORTANCE_MIN`, no sound/vibration/badge) reading `"Watching <computer>"` (no session titles or content).
- **Lifecycle transitions (`Core.kt` + `AlertService.kt`)**:
  1. **App in foreground (`onStart`)**: `AlertService` stops (no persistent foreground notification while app is on screen); `Core` keeps the link connected and `watcher` active; sends `Visible { visible: true }`.
  2. **App leaves screen (`onStop`)**:
     - If **phone notifications are enabled**, `POST_NOTIFICATIONS` is granted, **and** `phone.isLastDevice()` is `true` (and app is not locked): instead of disconnecting after 30 s, `Core` sends `Visible { visible: false }` (so the host drops to 60 s outside scans and stops active usage polling while watching!) and starts `AlertService` which keeps `watcher` draining `take_alerts()` and `take_link_log()`.
     - Otherwise (notifications off, permission denied, or desktop is last device): keeps today's exact 30 s disconnect behaviour (`Core.kt:93`) and starts **no** foreground service.
  3. **Desktop takes over while phone is backgrounded**: Host sends `Response::LastDevice { here: false }` over the open link -> `hq-mobile` queues `PhoneAlert::StandDown` -> `AlertService` clears posted notifications for that computer, calls `phone.disconnect()`, and calls `stopSelf()`. Zero persistent notification and zero background radio usage while the owner is back at their computer.
  4. **App Lock active**: If App Lock locks while backgrounded, the service may keep delivering **redacted** lock-screen notifications (see D4) if already connected before locking — or optionally pause when locked (see Q3); never connects fresh from a cold locked launch while locked (`android-app/spec.md:95`).
  5. **Host offline > 5 min while backgrounded**: After prolonged unreachable backoff (e.g., 10 min offline when the computer was shut down), backoff slows to 60 s (or stops cleanly if the user taps "Pause watching" action on the status notification) so a turned-off Mac does not drain battery overnight.

Rejected alternatives:
- `FOREGROUND_SERVICE_DATA_SYNC`: Android 15+ enforces a hard 6-hour runtime cap per 24 hours on `dataSync` services.
- Always-on foreground service even when desktop is used: shows a permanent notification and burns battery all day while sitting at the Mac.
- Keeping `Visible { visible: true }` in the background: would keep the host running 5 s outside-session scans and usage refreshes continuously while the phone sits in a pocket.

### D4. Android notification permissions, channels, Do Not Disturb, privacy, and tap navigation

- **Android 13+ permission (`POST_NOTIFICATIONS`)**:
  - Declared in `AndroidManifest.xml`.
  - Requested only when the owner turns on Notifications in Settings (or accepts a non-blocking prompt in Settings), never unsolicited on first launch before pairing. If denied, Settings explains clearly and opens system app notification settings; the app continues working normally with zero background service.
- **Notification channels**:
  1. `hq_alerts` ("Session alerts", `IMPORTANCE_HIGH`): used for `needs you`, `replied`, and `start failure`. Respects system **Do Not Disturb** automatically (never requests `ACCESS_NOTIFICATION_POLICY` or DND bypass).
  2. `hq_background_status` ("Background connection", `IMPORTANCE_MIN`, silent, no badge): used only by `AlertService` while background-watching.
- **Notification content & replacement**:
  - Same text as desktop (`openspec/specs/notifications/spec.md`):
    - Title: `display_title(session)` (plus ` · <computer>` when more than one computer is paired).
    - Body: `"<Agent> <reason>"` or `"Couldn't start: <reason>"`. Never includes prompt text, terminal output, or working folder.
  - One notification per `(computer_id, session_id)` using Android notification `(tag = "<computer_id>:<session_id>", id = 1)` so newer alerts replace older ones for the same session.
  - **App Lock lock-screen privacy**: When App Lock is enabled, set `VISIBILITY_PRIVATE` with a generic `publicVersion` (`"Headquarter"` / `"A session needs your attention"`) so session titles never appear on a locked screen until unlocked.
  - **Persistence & logs**: Alerts live in memory only in `hq-mobile` (`VecDeque<PhoneAlert>`) and Android's system notification shade; never written to `SharedPreferences`, `computers.json`, or `Logcat`. Link logs record only `alert service started` / `alert service stopped: desktop active` (no session titles or ids).
- **Tap-to-open**:
  - Tapping a notification delivers `(computer_id, session_id)` to `MainActivity` (`FLAG_ACTIVITY_SINGLE_TOP` / `onNewIntent`).
  - If App Lock is locked, stores the pending target and navigates directly to `Route.Session(session_id)` immediately after biometric/PIN unlock (switching selected computer first if needed).
- **Settings (`Settings.kt` & `SettingsScreen.kt`)**:
  - Toggles stored in `SharedPreferences("settings")`: `notifications_enabled` (default `false` until owner opts in and grants `POST_NOTIFICATIONS`), `notify_needs_you` (default `true`), `notify_replied` (default `true`).
  - Helper row in Settings when notifications are on: "Battery optimization" status (`PowerManager.isIgnoringBatteryOptimizations`) with one-tap link to Android's app battery settings so TECNO/realme users can allow Unrestricted background network without guesswork.

### D5. Protocol & wire changes (`PROTOCOL_VERSION` 16 -> 17)

- Add `Request::Interact {}` — allowed in `host/remote.rs::allowed()` for **both** `DeviceKind::Phone` and `DeviceKind::Desktop`; no response (`Tell` / fire-and-forget, or `Response::Done` if asked).
- Extend `Request::Device` (still refused from remote clients; injected solely by `host/remote.rs` after `Hello`) to include `id: Option<String>` and `kind: DeviceKind` (defaulting cleanly for tests).
- Add `Response::LastDevice { here: bool }` — pushed to subscribed connections on `Subscribe` and whenever `host.last_device` transitions.
- Bump `PROTOCOL_VERSION` from `16` to `17`: host, desktop, and Android app release together, and existing mismatch banners (`ComputerTooOld` / `AppTooOld`) guide updating as documented in `android-app/spec.md`.

## Failure behaviour

- **Notification permission revoked in Android settings**: `Core` checks `areNotificationsEnabled()` before starting `AlertService` or posting; if revoked, falls back to 30 s disconnect cleanly without crashing.
- **Android kills `AlertService` under memory pressure or OEM battery killer**: `START_NOT_STICKY` (or `START_REDELIVER_INTENT` only if `last_device` was still active — recommend `START_NOT_STICKY` so a killed process never silently reconnects without user awareness and drains battery in a restart loop); returning to the app reconnects normally.
- **Network drops while backgrounded**: `hq-mobile`'s existing exponential reconnect (extended to 60 s cap while in background mode) retries until network returns; reconnect does not fire retroactive alerts for existing states.
- **Host restarts while phone was backgrounded**: Host starts with `last_device = Local`; phone reconnects, receives `Response::LastDevice { here: false }`, and stands down cleanly rather than holding an orphaned background link.
- **Desktop disconnects without sending `Interact`**: `last_device` stays unchanged (disconnect is not interaction).

## Compatibility and rollback

- Protocol bump `16 -> 17`: host, desktop, and Android APK ship in the same release version. Older clients see the standard version-mismatch message.
- No SQLite schema migration or `computers.json` format break (only optional new keys in Android `SharedPreferences`).
- Rollback: owner toggles Notifications off in Android Settings (immediately reverts to 30 s disconnect) or releases a patch.

## Risks

- **OEM aggressive Doze / background kills (TECNO HiOS, Realme UI)**: Even with a `remoteMessaging` foreground service, OEM power managers may throttle QUIC keepalives after 15–30 minutes screen-off unless battery optimization is set to Unrestricted. Phase 1 tests this directly on the owner's phone on mobile data before finalizing.
- **Accidental `last_device` flip on desktop**: Any background/automatic desktop request accidentally counted as interaction would silently stop phone notifications. Mitigated by an explicit positive allowlist of intentional interactions + regression tests covering `List`, `Usage`, `Resources`, `Visible`, reconnect, and `is_terminal_report`.
- **Single-computer background limit**: If the owner has both MacBook and a Linux server paired on the phone, Option (a) v1 only watches the computer currently selected on the phone.

## Owner decisions (approved 2026-12-04)

1. **Delivery option**: **Option (a)** — Android `remoteMessaging` foreground service scoped strictly to when this phone is the host's last device used (`Visible { visible: false }`, stops and disconnects immediately on `LastDevice { here: false }`), with zero Play Services and zero hosted push relay.
2. **Last-device interaction rules**: On **phone**, foregrounding the unlocked Headquarter app (and any intentional action) claims `last_device = phone`. On **desktop**, window focus alone does **not** claim `last_device`; explicit user input (click, scroll, keystroke, or session action in the active window) sends throttled `Request::Interact {}` and claims `last_device = desktop`.
3. **App Lock while backgrounded**: Notifications continue arriving with redacted lock-screen text (`VISIBILITY_PRIVATE` + generic `"A session needs your attention"` public view) when App Lock is on.
4. **Desktop notifications while phone is last device**: Desktop keeps its existing focus-only suppression unchanged.
5. **`agy` `review` notifications**: Both desktop and phone suppress `"replied"` notifications while a session shows `Beside::Review`, matching `openspec/specs/agent-status/spec.md:172`.

## Real-device OEM battery finding (TECNO CN7c, Android 16 / HiOS, 2026-12-04)

- Live mobile-data verification (`research/evidence/phone-notifications/2026-12-04-tecno-cn7c.md`) confirmed sub-second `NeedsYou` (844 ms), `Clear` (131 ms), `agy` review suppression, 10 s settled `replied` (10.3 s), desktop `StandDown` (125 ms), tap-to-open intent routing, and zero leaked titles.
- On TECNO HiOS 16, AOSP **App info → Battery → Allow background usage → Unrestricted** updates `deviceidle` only; Transsion's separate `Usf_Hiber` freezer still freezes background apps after 4–5 s and destroys sockets via `Netd` unless the app is also set to Unrestricted in HiOS's **Battery & Power Saving → Power Consumption Ranking (Last 24H) → Headquarter → Power Consumption Behavior Control** (`Usf_Hiber/userImpl` `mode=1`, which is `exported=false` so Headquarter links directly to App info). The owner's official `com.alfonsusenrico.headquarter` (`uid=10196`) already carries `mode=1`; locked-screen verification runs on the signed APK upon release.
