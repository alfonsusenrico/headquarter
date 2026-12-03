# Daily-use findings verification

Implementation `18b938a` on macOS arm64. The local Windows test bundle contains the complete branch history through that commit.

| Check | Result |
| --- | --- |
| Rust formatting and workspace Clippy with warnings denied | Passed in the final project CI run |
| Desktop unit tests | 237 passed, 1 ignored |
| Host integration suite | 86 passed, 1 failed. The remaining failure was `pairing_codes_work_once_and_briefly` |
| Control on unmodified main (`c31d8a1`) | 84 passed, 1 failed in the same pairing test. Across repeated runs, the direct-connection timeout and short pairing-code lifetime assertions varied |
| Duplicate Claude hook with matching conversation ID | Failed before the guard (Working), passed after it (Done). Covered separately from the live-row outside-link regression |
| Concurrent remote redial by two desktop clients | Failed before serialization with a lost connection. Passed afterward, including a check for one new connection in the host log |
| Offline input and terminal retry policy | Passed. Transport loss is retryable, refusals end the attempt, and typed offline input produces feedback without queuing |
| Android CI tasks | ktlint, Android Lint, debug unit tests, debug APK and unsigned release APK passed independently |
| Dependency policy | Failed independently on RUSTSEC-2026-0543, RUSTSEC-2026-0620 and RUSTSEC-2026-0592. The lockfile and deny policy match main |
| OpenSpec strict validation | 19 items passed |
| Native Windows | Awaiting owner interaction check using the local branch bundle |

The synthetic relay experiment showed a stale frame during a prolonged outage and fresh frames after recovery. During an 85-second interruption the displayed frame stayed at 29, then advanced to 57 after reconnect. The first reconnection used two connections only 31 ms apart, which identified the race covered by the concurrent redial test.

The installed host had eight live rows and zero erroneously linked rows at inspection. The process-tree test demonstrates a mechanism that can give a false status. The exact source of the owner's earlier status report was unavailable.

The owner identified the original display fault on December 3 as a locally hosted Mac session. Its Unix socket stays connected when the agent loses its provider connection. Results from the remote terminal exercise alone cannot verify that incident.

On December 3, Claude Code 2.1.334 ran on the same Mac as the host against a loopback model-provider fixture. A terminal probe found the synthetic response marker and line 150 after a 100 → 38 → 100 column resize. Both remained visible while the provider dropped five requests and Claude displayed its retry message. After service resumed and the probe reattached, both markers were still present, the retry message had cleared and the host reported the session live. This sampled the rendered terminal grid. The run produced no before-and-after Mac window captures and did not compare every history line. The original garbling remains unexplained.

## Release-gate follow-up, 2026-12-03

The owner approved dependency remediation and stabilization of the pairing integration
test for 0.4.3. All five direct chrono consumers moved to Jiff 0.2.46. The patched
lockfile resolves curve25519-dalek 5.1.0, url 2.5.9 and pin-project-lite 0.2.19.
The existing cargo-deny policy passed all four categories. The full Rust run passed
672 tests with one ignored, including all 87 host integration tests, the duplicate-hook
and concurrent-redial regressions, and the new New York DST gap and fold test.
The expiry test uses its two-second deadline only for expiry. The other pairing cases
use the production lifetime. These results supersede the CI failures above for Rust.
The full project check then completed successfully, including ktlint, Android Lint, debug unit tests, debug and unsigned release APK builds, and strict OpenSpec validation (19 of 19).
