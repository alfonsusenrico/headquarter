# Tasks

## 1. Establish

- [ ] 1.1 D3: while a row is blank or wrongly "working", list processes (`ps -axo pid,ppid,command`
  filtered to claude), `claude agents --json` ids and `~/.claude/sessions/*.json` pids against
  `state.db` (ids and states only). Evidence: `research/evidence/daily-use-findings/`.
- [ ] 1.2 D5 experiment A, B, C. Evidence: captures of the app window only, host log lines; the
  chosen fix written into `design.md` D5 and a spec delta in `specs/terminal-pane`.

Expected Result: the status and reconnect causes are known.

## 2. Build

- [x] 2.1 D1 with unit tests of the Windows key forms.
- [x] 2.2 D2 with occlusion on every clickable header part and caption button.
- [x] 2.3 D3 with host tests (a hosted running row is never linked; a daemon copy's hook is not
  counted as the session's own).
- [x] 2.4 D4 with a test that the lines carry ids and states only.
- [x] 2.5 Implement and test recovery for the reproduced remote stream loss. The original local Mac symptom remains open under 1.2.

Expected Result: D1 to D5 built with tests.

## 3. Verify

- [ ] 3.1 `./scripts/check`; the Windows check on the pull request. Counts in `verification.md`.
- [ ] 3.2 Sandbox on the Mac: status lines, a stand-in daemon copy, reconnect A/B/C again.
- [ ] 3.3 Owner on Windows with a build from the branch: the three shortcuts, header drag and
  double-click, folder, meter and window buttons still click.
- [ ] 3.4 After acceptance: clean up sandboxes and scratch files.

Expected Result: the owner confirms on Windows and the Mac.

## 4. Delivery

- [ ] 4.1 After the owner accepts: archive, push `fix/daily-use-findings`, open the pull request,
  report its URL. Release on the owner's go.
