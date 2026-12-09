# Verification: Android keyboard viewport panning

Date: 2026-12-09
Branch: `fix/android-keyboard-viewport-pan` (base `main` `607d003`, `v0.7.0`)

## Commands and results

- `./gradlew ktlintCheck`: **passed**
- `./gradlew lintDebug` (warnings as errors): **passed**
- `./gradlew testDebugUnitTest`: **passed** (includes all 8 tests in `TerminalViewportTest`: `restingTerminalHeightStaysConstantAcrossImeAnimation`, `restingTerminalHeightEstimatesKeyGridWhenOpenedWithImeVisible`, `viewportDoesNotPanWhenKeyboardClosedOrShortContentFits`, `viewportPansToKeepPromptAndStatusVisibleAboveKeyboard`, `viewportFollowsVisibleCursorAboveBottomBand`, `pointerRowMapsThroughViewportPanOffset`, `scrollDeltaConsumesLocalImeBandBeforeCoreHistoryAndUnwindsInReverse`, `lastOccupiedRowDetectsTextAndColoredCells`)
- `./gradlew assembleDebug assembleRelease` (R8 minified release APK + `lintVitalRelease`): **passed**
- `openspec validate --all --strict`: **passed** (19/19 items)
- GitHub Actions (`linux` and `windows` PR checks): verified on PR after push.

## Root-cause evidence

- Empirical PTY experiment on `agy 1.5.27` with `cols = 50`:
  - Single rows-only resize (`50×42 -> 50×22`): `1` `\x1b[2J` clear (`584` bytes on empty screen).
  - Single resize back (`50×22 -> 50×42`): `1` `\x1b[2J` clear (`585` bytes).
  - 10-step 250 ms animated IME slide (`50×42 -> 50×22`): `10` `\x1b[2J` clears (`5,850` bytes).
- With resting PTY height measured outside `Modifier.imePadding()`, IME show/hide keeps `(cols, rows)` constant across every animation frame and sends zero `Request::Resize` events.
