# Verification: `add-phone-notifications`

Date: 2026-12-04
Branch: `feat/phone-notifications` (from `main` `5bbc74f`)

## Checks Run

1. **`./scripts/check`** — **PASSED** (exit 0)
   - `cargo fmt --all --check`: passed.
   - `cargo clippy --workspace --all-targets --locked -- -D warnings`: passed (0 warnings).
   - `cargo test --workspace --locked`: **677 passed, 0 failed, 1 ignored** (including 89 host integration tests in `crates/hq-cli/tests/host.rs`, 222 `hq-app`, 125 `hq-signals`, 59 `hq-protocol` including shared `notifications` engine and `agy` review suppression, 33 `hq-daemon`, 32 `hq-mobile`, 31 `hq-config`, 20 `hq-discovery`, 19 `hq-store`, 18 `hq-cli`, 9 `hq-daemon`, 8 `hq-remote`, 6 `hq-links`, 3 `hq-probe`, 2 `hq-client`, 1 `hq-probe`).
   - `cargo deny check`: `advisories ok, bans ok, licenses ok, sources ok`.
   - Android (`./scripts/android-core`, `ktlintCheck`, `lintDebug` with `warningsAsErrors = true`, `testDebugUnitTest` including `AlertNotifierTest`, `assembleDebug`, `assembleRelease` with R8): passed.
   - `openspec validate --all --strict`: **20 passed, 0 failed**.
2. **Sandbox end-to-end host + phone core verification** — **PASSED** (`last_device_tracks_intentional_interaction_across_devices` and `phone_core_alerts_notify_clear_settle_and_stand_down` in `crates/hq-cli/tests/host.rs`):
   - Verified `LastDevice` starts `Local`, switches to Phone A on `Interact` without colliding with Phone B sharing the same display name, ignores background `List`/`Usage`/`Resources`/`Visible`/`Focus`/`Resize` and terminal DA1 reply `\x1b[?62;c`, switches immediately to a paired remote `Desktop` (`Windows PC`) or local typing, and broadcasts `here = false` to phones.
   - Verified real `hq_mobile::Phone` in background mode (`Visible { visible: false }`) emits `PhoneAlert::Notify` immediately on `NeedsYou`, `PhoneAlert::Clear` when work resumes, `PhoneAlert::Notify` after the real 10 s `PendingReplies` quiet window on `DoneUnread`, and `PhoneAlert::StandDown` immediately on desktop `Interact`.
   - Verified zero session titles appear in host `agentd.log` or `phone.take_link_log()`.

## Real-Device Mobile-Data Verification (TECNO CN7c, 2026-12-04) — PASSED (Pipeline) / Signed-APK Locked Check Pending Release

Recorded in `research/evidence/phone-notifications/2026-12-04-tecno-cn7c.md` (Android 16 / HiOS on mobile data, Mac sandbox host on Wi-Fi over `aps1-1.relay.n0.iroh.link`):
- `POST_NOTIFICATIONS` requested only when enabling Session notifications; zero `AlertService` when off; `AlertService` (`isForeground=true`, `types=0x00000200` `remoteMessaging`) starts cleanly on `onStop` when phone is last device.
- Live timings over mobile data: `NeedsYou` **844 ms**, `Clear` **131 ms**, `agy` review silent for 12 s, settled `replied` **10,302 ms** (silent at 6 s), desktop `Interact` `StandDown` **125 ms**, tap-to-open intent routing verified, zero titles in `logcat`, `agentd.log`, `computers.json`, or `settings.xml`.
- Caught and fixed real-device stale-socket `want_interact` reconnect race (flushing `Request::Interact` before `Subscribe` when foregrounded, never on background reconnect; covered by `interact_survives_stale_socket_and_never_steals_in_background`).
- TECNO HiOS `Usf_Hiber` freezes non-whitelisted `com.alfonsusenrico.headquarter.debug` (`uid=10305`) 4–5 s after `Home` even with AOSP Unrestricted and Recents lock; official `com.alfonsusenrico.headquarter` (`uid=10196`) already carries HiOS `mode=1`, so locked-screen background verification runs directly on the signed release APK per owner go.

## Remaining Before Release Sign-Off

- Hosted Windows PR CI (`windows.yml`, runs on each PR).
- Locked-screen background check on the signed release APK (`uid=10196`, HiOS `mode=1`) right after the coordinated release builds.

## Resource-Friendliness Impact

- Zero background service, zero radio usage, and 30 s disconnect preserved whenever notifications are off, permission is denied, or a desktop was used last.
- While background-watching as last device: sends `Visible { visible: false }` so the host drops to 60 s outside scans and pauses usage polling; caps background reconnect backoff at 60 s; drives the 10 s reply timer with a single zero-CPU `tokio::select!` deadline (no polling thread); uses `START_NOT_STICKY` so Android never loops a killed service; immediately stops `AlertService` and disconnects QUIC on `StandDown` when desktop is used.
- Desktop `Request::Interact` is throttled to at most once every 5 s while desktop is already active, and sends immediately only after another device took over.
