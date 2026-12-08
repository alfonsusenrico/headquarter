# Tasks

- [x] Buffer interleaved push frames during setup `List`, guard runtime `SessionsChunk`, and stamp `initial_started` in `crates/hq-mobile/src/link.rs`.
- [x] Expose `folder_exists` on `mirror::Row` and filter `!folder_exists` in `Mirror::past()`.
- [x] Update `HomeScreen.kt`, `SessionScreen.kt`, and `HomeOfflineTest.kt` (`ON_RESUME`, `while` loop, shared `isOffline`, `isBreathingLink`, `movedFolderGuidance`).
- [x] Run Rust fmt/clippy/`hq-mobile` tests, Android Gradle (`ktlintCheck lintDebug testDebugUnitTest assembleDebug`), and `openspec validate --all --strict`.
