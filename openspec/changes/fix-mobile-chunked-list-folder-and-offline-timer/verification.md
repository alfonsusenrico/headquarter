# Verification

Verified on `fix/mobile-chunked-list-folder-and-offline-timer` working tree (parent `0bf761a`):

- `cargo fmt --check`: passed
- `cargo clippy --workspace --all-targets --locked -- -D warnings`: passed
- `cargo test --locked -p hq-mobile`: 39 passed, 0 failed
- `JAVA_HOME=/opt/homebrew/opt/openjdk@17 mobile/android/gradlew -p mobile/android ktlintCheck lintDebug testDebugUnitTest assembleDebug`: BUILD SUCCESSFUL (`ktlintCheck`, `lintDebug` with warnings as errors, `testDebugUnitTest`, `assembleDebug`)
- `openspec validate --all --strict`: passed
