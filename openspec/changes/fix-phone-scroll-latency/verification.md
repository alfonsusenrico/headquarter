# Phone scroll latency verification

Tested on local branch `fix/phone-scroll-latency` (rebased onto `main` `5bbc74f` / v0.4.3), macOS arm64.

## Automated checks (`./scripts/check`)

| Check | Result |
| --- | --- |
| `cargo fmt --all --check` | Passed |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | Passed |
| `cargo test --workspace --locked` | **680 passed, 0 failed, 1 ignored** (includes D1 3-deep/16 KB/stale/ID tests in `hq-mobile`, D2 `pick_relay`/`relay_log_line`/`is_n0_relay` tests in `hq-remote`, D3 fallback target tests in `hq-remote` + `hq-mobile`, D4 `DragStats` log-format test in `hq-mobile`, and 89/89 host integration tests in `hq-cli` including `subscribed_usage_request_does_not_block_on_slow_codex_read` and `own_relays_skip_n0_measurement`) |
| `cargo deny check` | Passed (`advisories ok, bans ok, licenses ok, sources ok`) |
| Android `./gradlew ktlintCheck lintDebug testDebugUnitTest assembleDebug assembleRelease` (including `./scripts/android-core`) | Passed |
| `openspec validate --all --strict` | Passed (20/20) |

## Sandbox runtime checks (2026-12-04)

- **Phase 1.1 (`relay-probe 660`)**: `research/evidence/phone-scroll-lag/2026-12-04-relay-probe-11m.log` (26 reports; QAD IPv4 to Singapore answered 26/26 at 32–99 ms today while incremental reports confirmed QAD-only probing).
- **Phase 1.2 (multi-relay dial)**: `research/evidence/phone-scroll-lag/2026-12-04-multi-relay-dial.md` (stored-Frankfurt control timed out at 15,016 ms; single `RelayMode::Default` dial with all 4 n0 relays reached Singapore in 302 ms normal / 328 ms relay-only with Singapore last).
- **Phase 3 end-to-end sandbox (`HQ_DATA_DIR=/private/tmp/hq-scroll-v3-*`, cleaned up after)**:
  - **D2 unpinned host**: logged `remote relay url=https://aps1-1.relay.n0.iroh.link./ ms=36 others=https://euc1-1.relay.n0.iroh.link./:205,https://use1-1.relay.n0.iroh.link./:249,https://usw1-1.relay.n0.iroh.link./:193` and reported `aps1-1` in `hq remote status`.
  - **D3 relay switch without re-pairing**: sandbox host paired on Frankfurt (`euc1-1`), restarted on Singapore (`aps1-1`); rebuilt `phone-standin` reconnected automatically in **8,628 ms** (well under the 15 s spec limit after tightening stored-relay timeout to 8 s when n0 fallback is available) and updated `computers.json` to `https://aps1-1.relay.n0.iroh.link./`.
  - **D1 + D4 live scroll drag**: 4 s fullscreen drag against light synthetic agent sent 190 batches (`scroll batches=190 answer_ms median=44 max=156 deepest=3 path=direct` logged 1 s after drag end with no session content); 4 s drag against heavy ~24 KB repaint agent stayed connected (`scroll batches=117 answer_ms median=47 max=141 deepest=3 path=direct`, with unit test proving exact 16 KB cap drops back to 1 batch at a time).

## Not yet verified

- **Task 3.2 real Claude Code through `pty_counter.py` relay-only benchmark** (synthetic light + heavy fullscreen agents verified above; real Claude Code relay-only `pty_counter.py` run and real-phone mobile-data test in Task 3.4 await owner confirmation / go-ahead to install debug APK on the connected phone).
- **Task 3.3 11-minute unpinned host hold** (initial bind, relay selection log, and restart failover verified; full 11-minute sandbox daemon hold not re-run after Phase 1.1's 11-minute probe).
- **Windows PR check (`windows.yml`)**: runs when the branch is pushed for PR.
