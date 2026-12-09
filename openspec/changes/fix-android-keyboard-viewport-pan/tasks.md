# Tasks: Android keyboard viewport panning

## Phase 1: Fixed resting PTY height & local IME viewport pan

- [x] Separate resting terminal height (`BoxWithConstraints` outside `imePadding()`) from visible above-keyboard canvas height in `SessionScreen.kt`, and implement `terminalViewport`, `screenRowAt`, `splitScrollDelta`, `restingTerminalHeightPx`, `lastOccupiedRow`, `.clipToBounds()`, and 150 ms post-open resize debounce in `TerminalView.kt`.
  - Evidence: `TerminalViewportTest` unit tests and `./gradlew ktlintCheck lintDebug testDebugUnitTest assembleDebug assembleRelease`.
- Expected Result: Keyboard open/close sends zero `Request::Resize` calls while smoothly panning the terminal viewport to keep active content and cursor above the keyboard.

## Phase 2: Verification & PR delivery

- [x] Run Android Gradle checks (`ktlintCheck`, `lintDebug`, `testDebugUnitTest`, `assembleDebug`, `assembleRelease`) and `openspec validate --all --strict`, record evidence in `verification.md`, push `fix/android-keyboard-viewport-pan`, open a PR against `main`, and verify GitHub CI (`linux` and `windows`) passes.
  - Evidence: local Gradle test/lint/APK output, `openspec validate --all --strict`, and GitHub CI run links.
- Expected Result: Clean PR ready for owner review and merge.
