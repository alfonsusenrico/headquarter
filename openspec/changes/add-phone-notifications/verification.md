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

## Not Run Yet (Awaiting Owner Go)

- Real-device Android mobile-data Doze & lock-screen walkthrough on the owner's phone (Tasks 1.1 & 4.3: installing debug APK, verifying `POST_NOTIFICATIONS`, locked-screen App Lock redaction, Do Not Disturb, battery optimization behavior, and desktop stand-down live).
- Hosted Windows PR CI (`windows.yml`, runs once PR is opened on owner's go).

## Resource-Friendliness Impact

- Zero background service, zero radio usage, and 30 s disconnect preserved whenever notifications are off, permission is denied, or a desktop was used last.
- While background-watching as last device: sends `Visible { visible: false }` so the host drops to 60 s outside scans and pauses usage polling; caps background reconnect backoff at 60 s; drives the 10 s reply timer with a single zero-CPU `tokio::select!` deadline (no polling thread); uses `START_NOT_STICKY` so Android never loops a killed service; immediately stops `AlertService` and disconnects QUIC on `StandDown` when desktop is used.
- Desktop `Request::Interact` is throttled to at most once every 5 s while desktop is already active, and sends immediately only after another device took over.
