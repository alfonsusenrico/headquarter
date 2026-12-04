# Tasks

Status: approved by owner on 2026-12-04 (D0.1 = 45 s).

- [x] 1.1 Upgrade `paint_qr` in `crates/hq-cli/src/remote.rs` to choose truecolor, 256-color RGB cube, ANSI-16 fallback, or plain output, with unit tests covering every branch.
- [x] 1.2 Lower `CANT_REACH_MS` to 45 s in `HomeScreen.kt`, update `ComputerRow` and `ConnectionBanner` cleanly at the 45 s boundary via `LaunchedEffect`, and add Kotlin unit tests in `HomeOfflineTest.kt`.
- [x] 1.3 Run `./scripts/check` (including ktlint, Android Lint, Kotlin unit tests, APK builds, and strict OpenSpec validation) and record results in `verification.md`.
