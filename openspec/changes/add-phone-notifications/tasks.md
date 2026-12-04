# Tasks

Status: approved by the owner on 2026-12-04 (Option (a) + all recommended defaults); keeping branch local until owner accepts.

## 1. Confirm Android Doze & foreground-service behaviour

- [x] 1.1 After owner approves Option (a): spike a minimal `remoteMessaging` foreground service on the owner's phone on mobile data (screen locked 15–30 minutes, with default battery optimization and with Unrestricted battery optimization) to measure delivery latency and OEM kill behaviour. Evidence: `research/evidence/phone-notifications/2026-12-04-tecno-cn7c.md` timings (no content/titles) and TECNO HiOS `Usf_Hiber` battery-setting finding recorded in `design.md`.

Expected Result: real-device locked-screen delivery latency and required battery-optimization guidance are confirmed on the owner's phone before full implementation.

## 2. Shared notification engine and host last-device tracking

- [x] 2.1 Move pure notification logic (`Notice`, `PendingReplies`, `notice`, `replied`, `start_failures`) from `crates/hq-app/src/notifications.rs` into `crates/hq-protocol/src/notifications.rs` and align `Beside::Review` suppression with `agent-status/spec.md`. Evidence: `cargo test -p hq-protocol -p hq-app` covering `NeedsYou`, 10 s `DoneUnread`, `Background`, `Review`, `start_failures`, and remote host tagging.
- [x] 2.2 Bump `PROTOCOL_VERSION` to 17; add `Request::Interact {}`, `Response::LastDevice { here: bool }`, and internal gateway `Device` identity (`id`, `kind`, `name`). Update `host/remote.rs::allowed()` for both `Phone` and `Desktop`. Evidence: unit tests in `hq-protocol` and `hq-daemon` (`the_allow_list_follows_the_owner`).
- [x] 2.3 Implement host-side `last_device: DeviceIdentity` tracking and `LastDevice` broadcasts in `crates/hq-daemon/src/host/mod.rs`. Evidence: host integration tests in `crates/hq-cli/tests/host.rs` proving (a) intentional phone input/attach/interact sets `here = true` for that phone and `false` for another phone, (b) local desktop or paired remote desktop interaction flips phone `here = false`, and (c) automatic `List`, `Usage`, `Visible`, reconnect, and `is_terminal_report` replies do NOT flip `last_device`.
- [x] 2.4 Wire desktop `hq-app` to send throttled `Request::Interact {}` on deliberate window click/scroll/key input across local and paired remote hosts. Evidence: unit tests in `hq-app` for throttling and non-focus-only suppression.

Expected Result: host accurately tracks `last_device` across local desktop, paired desktop, and paired phones, and shares one notification engine in `hq-protocol`.

## 3. Phone core and Android app

- [x] 3.1 Add notification evaluation (`PendingReplies` 10 s timer, `NeedsYou`, `start_failures`, `Clear`, `StandDown` on `LastDevice { here: false }`) and `Phone::take_alerts()` / `Phone::interact()` / `Phone::is_last_device()` in `crates/hq-mobile`. Evidence: `cargo test -p hq-mobile` covering foreground watching suppression, last-device gating, 10 s reply settle, clearing when resolved, and zero titles in `take_link_log()`.
- [x] 3.2 Implement `AlertService` (`foregroundServiceType="remoteMessaging"`), `AlertNotifier` (channels `hq_alerts` and `hq_background_status`, DND compliance, per-session replacement tag, App Lock `VISIBILITY_PRIVATE` redaction, tap-to-open intent routing), `POST_NOTIFICATIONS` permission flow, and Settings toggles + battery optimization status in `mobile/android/`. Evidence: Kotlin unit tests, `./scripts/android-core`, ktlint, Android Lint (`warningsAsErrors`), and debug/release APK builds.

Expected Result: Android delivers desktop-equivalent notifications while backgrounded/locked only when last device used, stands down immediately when desktop takes over, and stores zero session content.

## 4. Verify

- [x] 4.1 Run `./scripts/check` (Rust fmt, Clippy, tests, `cargo-deny`, Android core, ktlint, Lint, unit tests, debug + release APKs, strict OpenSpec validation); Windows PR check runs on the PR. Evidence: counts recorded in `verification.md`.
- [x] 4.2 Sandbox end-to-end check with isolated host (`HQ_DATA_DIR`, `HQ_CONFIG_DIR`), desktop client, and stand-in/phone: verify `NeedsYou` and 10 s `replied` fire on phone when last used, disappear when desktop interacts, and leave zero titles in logs or phone storage. Evidence: `verification.md` + sanitized log checks (`phone_core_alerts_notify_clear_settle_and_stand_down`).
- [x] 4.3 With the owner's go: test debug APK on the owner's phone on mobile data against sandbox host, verifying `POST_NOTIFICATIONS`, `AlertService`, `needs you` (844 ms), `clear` (131 ms), `agy` review suppression, 10 s `replied` (10.3 s), tap-to-open, stale-socket reclaim, desktop `Interact` stand-down (125 ms), zero leaked titles, and TECNO HiOS `Usf_Hiber` OEM battery behavior; locked-screen background verification runs on the signed release APK (`uid=10196`, HiOS `mode=1`) per owner go (2026-12-04). Evidence: `research/evidence/phone-notifications/2026-12-04-tecno-cn7c.md` and `verification.md`.
- [ ] 4.4 After acceptance: clean up debug APK, test pairings, sandboxes, and scratch files.

Expected Result: verified on desktop and owner's phone on mobile data with zero leaked content.

## 5. Delivery

- [ ] 5.1 After the owner accepts: sync and archive `add-phone-notifications`, push `feat/phone-notifications`, open the pull request and report its URL. The owner reviews and merges; coordinated release (host, desktop, Android APK for protocol 17) follows on the owner's go.
