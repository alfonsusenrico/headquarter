# Tasks

## 1. Settle what iroh does

- [ ] 1.1 The home relay flips on this Mac's network: `relay-probe` with n0's default map for 11
  minutes. Evidence: `research/evidence/phone-scroll-lag/`, Singapore preferred at the full
  reports and another relay between them.
- [ ] 1.2 D3 mechanism: a sandbox host pinned to Singapore, the stand-in phone storing Frankfurt,
  dialling an address that names all four n0 relays with a map of all four. Evidence: connected
  or not, and how long; if not, the in-turn fallback is written into `design.md` D3 before 2.4.

Expected Result: the relay flip is shown, and D3's mechanism is known.

## 2. Build

- [ ] 2.1 D1, up to three batches in flight under a 16 KB output budget. Evidence: unit tests in
  `hq-mobile` (three out at once with small output; one at a time after 16 KB; answers taken
  oldest first; a 2 s stale batch leaves the queue; kept lines stay one batch).
- [ ] 2.2 D4, a scroll line in the link log after a drag. Evidence: a unit test of the line (counts,
  median, max, deepest, path, no content); `AGENTS.md` phone-log rule updated.
- [ ] 2.3 D2, the host's relay choice. Evidence: unit tests of the choice (fastest wins; switch only
  under two thirds or when unreachable; no answers falls back to iroh's choice; own relays skip
  it); a host test that the log line names the relay without other data.
- [ ] 2.4 D3, devices dial n0's other relays when the stored one fails, phone and desktop client.
  Evidence: unit tests of the relays and address used after a failed dial (n0 stored: all four;
  own relay: only it).

Expected Result: the code does D1 to D4 with tests.

## 3. Verify

- [ ] 3.1 `./scripts/check`, `./scripts/android-core`, the Android build and Lint; the Windows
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
  open the pull request and report its URL. The owner merges; the release (0.4.3) follows on
  the owner's go.
