# Verification: `fix-codebase-audit`

Date: 2026-12-04
Branch: `fix/codebase-audit-findings` (from `main` `5bbc74f`)

## Checks Run

1. **`./scripts/check`** — **PASSED** (exit 0)
   - `cargo fmt --all --check`: passed.
   - `cargo clippy --workspace --all-targets --locked -- -D warnings`: passed (0 warnings).
   - `cargo test --workspace --locked`: **683 passed, 0 failed, 1 ignored** (including all 87 host integration tests in `crates/hq-cli/tests/host.rs`, 239 `hq-app` tests, 129 `hq-signals` tests, 42 `hq-protocol` tests, 34 `hq-mobile` tests, 33 `hq-config` / `hq-daemon` tests, 20 `hq-discovery`, 19 `hq-store`, 18 `hq-cli`, 9 `hq-daemon`, 8 `hq-remote`, 6 `hq-links`, 3 `hq-probe`, 2 `hq-client`, 1 `hq-probe`).
   - `cargo deny --locked check`: `advisories ok, bans ok, licenses ok, sources ok`.
   - Android (`./scripts/android-core`, `ktlintCheck`, `lintDebug` with `warningsAsErrors = true`, `testDebugUnitTest`, `assembleDebug`, `assembleRelease` with R8): passed.
   - `openspec validate --all --strict`: **20 passed, 0 failed**.
2. **`sh scripts/test-install.sh`** — **PASSED** (`all installer checks passed (aarch64-apple-darwin)`, including self-signed keychain certificate creation, `600` permissions, untouched keychain search list without `eval`, and reinstall certificate retention).

## Not Run Locally

- Windows native `cargo clippy --locked -p hq-app --no-default-features -- -D warnings` and Windows `cargo test` (`windows.yml` runs on GitHub `windows-latest` once a PR is opened; on macOS without full Xcode, `--no-default-features` attempts Metal shader compilation via `xcrun metal`).
- Physical Android device install/walkthrough (kept untouched until owner requests real-device test).

## Resource-Friendliness Impact

- Eliminated leaked QUIC connections on device reconnect (`previous.close(...)`) and `Phone::drop()` teardown.
- Eliminated zombie/stalled remote reader threads on stream disconnect (`Notify` + `recv.stop(0)` on `Writer::finish()`).
- Eliminated unbounded in-memory host caches (`HistoryReader::files` and `DetailsBook` eviction) and unbounded rollout partial line buffers (`CodexRollout` `MAX_READ` cap).
- Eliminated orphaned child PTYs/shells on post-spawn failure and concurrent `resume`/`shell_for` races.
- Eliminated active CameraX camera + analyzer drain after leaving Android `PairScreen`, and bounded `SendImage` bitmap decoding to `<= 10 MiB` with `bitmap.recycle()`.
- Moved desktop remote keystroke/control sends onto bounded background channels so a stalled link never blocks the GPUI UI thread.
