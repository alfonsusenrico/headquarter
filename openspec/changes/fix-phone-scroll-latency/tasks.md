# Tasks

## 1. Settle what iroh does

- [x] 1.1 The home relay flips on this Mac's network: `relay-probe` with n0's default map for 11
  minutes. Evidence: `research/evidence/phone-scroll-lag/2026-12-04-relay-probe-11m.log` (26
  reports, full HTTPS+QAD at 3 s / 306 s / 611 s, 23 QAD-only incremental reports; on 2026-12-04
  QAD IPv4 to Singapore answered 26/26 at 32–99 ms so no flip occurred today, unlike 2026-11-16).
- [x] 1.2 D3 mechanism: a sandbox host pinned to Singapore, the stand-in phone storing Frankfurt,
  dialling an address that names all four n0 relays with a map of all four. Evidence:
  `research/evidence/phone-scroll-lag/2026-12-04-multi-relay-dial.md` (single multi-relay dial
  connected in 302 ms normal / 328 ms relay-only with Singapore last and received Singapore in
  `RemoteWelcome`; stored-only control timed out at 15,016 ms; D3 stands without in-turn fallback).

Expected Result: the relay flip is shown, and D3's mechanism is known.

## 2. Build

- [x] 2.1 D1, up to three batches in flight under a 16 KB output budget. Evidence: unit tests in
  `hq-mobile` (`up_to_three_scroll_batches_are_in_flight_while_output_stays_under_budget`,
  `heavy_output_falls_back_to_one_batch_at_a_time`,
  `a_batch_is_at_most_ten_reports_and_one_is_kept`,
  `an_unanswered_batch_stops_holding_after_two_seconds_and_ignores_stale_answer`,
  `opposite_drags_cancel_out_and_history_scrolls_at_once`) plus `subscribed_usage_request_does_not_block_on_slow_codex_read` in `hq-cli`.
- [x] 2.2 D4, a scroll line in the link log after a drag. Evidence: `drag_stats_logs_timings_only_without_content` in `hq-mobile`; `AGENTS.md` phone-log rule updated.
- [x] 2.3 D2, the host's relay choice. Evidence: `pick_relay_chooses_fastest_and_switches_only_under_two_thirds_or_unreachable` in `hq-remote`; `own_relays_skip_n0_measurement` in `hq-cli`; live sandbox `remote relay url=... ms=... others=...` log verified.
- [x] 2.4 D3, devices dial n0's other relays when the stored one fails, phone and desktop client.
  Evidence: `fallback_relays_cover_n0_only_and_leave_own_relays_alone` and
  `fallback_address_names_all_n0_relays_and_leaves_own_relays_alone` in `hq-remote`,
  `fallback_dial_uses_all_n0_relays_for_n0_hosts_and_none_for_own_relays` in `hq-mobile`, and live
  sandbox Frankfurt->Singapore reconnect in 8.6 s without re-pairing.

Expected Result: the code does D1 to D4 with tests.

## 3. Verify

- [x] 3.1 `./scripts/check`, `./scripts/android-core`, the Android build and Lint; the Windows
  check runs on the pull request. Evidence: counts in `verification.md`.
- [ ] 3.2 Sandbox, real Claude Code through `pty_counter.py`, the relay-only stand-in, a 10 s drag
  through Singapore. Evidence: time between batches and screen settle against the 0.4.2 run
  (78 ms median); the stand-in repainting agent keeps the link and settles within 2 s.
- [ ] 3.3 Sandbox host with no `[remote] relays`: it homes on Singapore and stays for 11 minutes;
  then pinned elsewhere and restarted, the stand-in reconnects without pairing. Evidence: host log
  relay lines and the stand-in's link log.
- [ ] 3.4 With the owner's go: a debug APK on the owner's phone on mobile data, a minute of
  scrolling a fullscreen Claude Code session. Evidence: the scroll lines from `adb logcat` (timings
  only) and the owner's word on the feel.
- [ ] 3.5 After acceptance: remove the debug app and its pairing, sandboxes and scratch files.

Expected Result: scrolling answers sooner on the owner's phone, and relay changes no longer
strand devices.

## 4. Delivery

- [ ] 4.1 After the owner accepts: sync and archive the change, push `fix/phone-scroll-latency`,
  open the pull request and report its URL. The owner merges; the next release (0.4.4 or as the
  owner says) follows on the owner's go.
