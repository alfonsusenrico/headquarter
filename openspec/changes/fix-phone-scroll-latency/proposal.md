# Scroll on the phone within a round trip, through the nearest relay

Status: approved by the owner on 2026-12-02 for implementation after the daily-use findings.

## Why

After 0.4.2 the phone keeps its link while scrolling, but the owner finds scrolling a Claude Code
session "very laggy and delayed" (2026-11-16, phone on mobile data, Mac on Wi-Fi, so always
relayed). Measured (`research/evidence/phone-scroll-lag/`):

- The Mac's home relay was Frankfurt or US West. iroh picks the home relay by QUIC address
  discovery (QAD, UDP) latency, and from the Mac's network QAD to n0's Singapore relay never
  answers. Singapore shows up only in iroh's full report every 5 minutes (HTTPS probe), so the
  home relay flips. Relayed round trip: Singapore 92 ms, Frankfurt 400 ms, US West 439 ms.
- When the host's relay changes, a paired phone that stored the old relay cannot reach it again
  (sandbox: 6 attempts over 150 s, none connected) until it is paired again.
- The owner pinned Singapore with `[remote] relays` and paired again: "still delayed but better".
- Real Claude Code sends about 85 bytes per wheel report (4 KB/s while dragging), far under the
  relay's 47 KB/s. Each scroll update waits for the answer to the batch before it (one batch in
  flight, fix-phone-scroll-link D5): about 78 ms between batches even with both ends on this
  Mac; the phone's mobile leg adds to it.

## Expected Outcome

- Dragging a Claude Code session on the phone over a relay moves the conversation in steps about
  a third as far apart in time as now, and stops with the finger.
- With no `[remote] relays` setting, the Mac uses the relay nearest to it (Singapore from the
  owner's network) and stays there, so the owner's pin is no longer needed.
- When the host's relay changes anyway, a paired phone or computer reconnects within seconds,
  without pairing again.
- The phone's log shows how long scroll answers took, so a check on the owner's phone has numbers.

## What Changes

- Phone core: up to three scroll batches in flight while the agent's output since the oldest
  unanswered one stays under 16 KB; one at a time otherwise, as now (D1).
- Host: with no own relays set, it measures n0's relays itself (TCP connect time) and homes on
  the fastest, checking again every 10 minutes and when its relay is unreachable (D2).
- Phone and desktop client: when the stored relay does not reach the host, dial again naming n0's
  other relays too (D3). Phase 1 checks how iroh dials an address with several relays.
- Phone link log: one line per drag with batches sent, answer times and the most in flight (D4).
  The project rule "logs carry connection events only" becomes "connection events and link
  timings".

## Non-goals

- Moving the phone's screen before the agent redraws (predictive scrolling): Claude Code's fixed
  input box and status rows would move with it.
- An own relay server: the 47 KB/s cap is not what limits Claude Code here.
- A direct path on mobile data (carrier NAT).
- Reporting the QAD selection behaviour to iroh upstream: a separate, outward step the owner
  decides on.
- Removing the owner's `[remote] relays` pin: the owner's call after this ships.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `android-app`: scrolling with several batches in flight; scroll timings in the phone's log.
- `remote-control`: the host chooses its relay; a paired device finds a host whose relay changed;
  the relay choice is logged.

No new project capability; `deployed` standards apply as today (events-only logs).

## Impact

- `crates/hq-mobile` (`terminal.rs` scroll batches, `lib.rs` answers and log, `link.rs` dial),
  `crates/hq-remote` (`lib.rs` bind, `client.rs` desktop dial), `crates/hq-daemon`
  (`host/remote.rs` relay choice).
- No protocol change (the welcome already carries the relay); a release of host, apps and APK
  together (0.4.3).
- `AGENTS.md`: the phone-log rule line.
- Verified against Claude Code v2.1.325 (fullscreen), iroh 1.4.1, n0's public relays.
