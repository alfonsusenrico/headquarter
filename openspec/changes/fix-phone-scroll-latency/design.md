# Design: scroll within a round trip, through the nearest relay

## Context

Evidence: `research/evidence/phone-scroll-lag/summary.md` and
`relay-switch-strands-phone.md`; tools in `research/prototypes/relay-probe` and
`research/prototypes/phone-scroll-repro/pty_counter.py`.

- Scroll pacing today (fix-phone-scroll-link D5): a drag on a full-screen agent sends at most
  one batch (up to 10 wheel reports) and waits for the answer to a `Request::Usage {}` sent right
  behind it before the next. Lines that arrive meanwhile are kept (up to one batch). A batch
  without an answer for 2 s counts as answered.
- Relays: `hq_remote::bind` uses `RelayMode::Default` (n0's four relays) unless `[remote] relays`
  names the owner's own. iroh 1.4.1 picks the home relay from its net reports: full reports every
  5 minutes run HTTPS and QAD probes, incremental ones only QAD (`ProbePlan::with_last_report`
  plans nothing else), and the choice considers only relays in the current report.
- The phone binds with a relay map holding only the computer's stored relay and dials an address
  naming it (`relays_for`, `address`). The welcome updates the stored relay. The desktop client
  binds with n0's relays and dials the stored relay (`client.rs`).

## Goals and non-goals

Goals: fewer round trips between a drag and the screen; the host on its nearest relay; devices
that follow a host's relay change. Non-goals: in the proposal.

## Decisions

### D1. Up to three scroll batches in flight, under an output budget

`ScrollBatch` keeps the send time of each unanswered batch (a queue, oldest first; answers come
back in order because the host answers requests in order). A new batch goes when fewer than 3 are
unanswered and the output received since the oldest unanswered batch was sent is under 16 KB.
Otherwise the lines wait, as now. A batch unanswered for 2 s is dropped from the queue, as now.
Lines kept while waiting stay at one batch (10).

Numbers: Claude Code's output was 274 bytes per batch (median), 701 at most, so it always runs
three deep. The stand-in agent that repaints its whole screen per report (about 23 KB per batch)
drops back to one in flight, which kept the link in fix-phone-scroll-link.

Rejected: two or three in flight without a budget (an agent that repaints heavily would queue
behind the relay again, the 0.4.1 failure); larger batches (bigger jumps, not sooner ones);
moving the phone's screen ahead of the agent (Claude Code's fixed rows would move too).

### D2. The host chooses its relay by TCP connect time

When `[remote] relays` is empty, the gateway measures each of n0's default relays before binding:
TCP connect to port 443 of the relay's host, three tries, the fastest kept, 2 s timeout each. It
binds with a relay map holding the fastest relay only. Every 10 minutes, and when its home relay
has been disconnected for 30 s, it measures again and switches (`insert_relay` the new one, then
`remove_relay` the old) when the fastest takes under two thirds of the current relay's time or the
current one did not answer. If no relay answers, it binds with `RelayMode::Default` and lets
iroh choose, measuring again at the next check. Each choice is logged: `remote relay
url=<url> ms=<fastest> others=<url:ms,...>`.

Rejected: iroh's own choice (flips between Singapore and US West or Frankfurt on the owner's
network); patching iroh (a vendored fork to maintain; an upstream report is the owner's call);
always Singapore (wrong for a host elsewhere, such as the owner's server); HTTPS probes of our own
(TLS adds time and a client dependency; a TCP connect is one round trip and needs nothing new).

Unchanged: with `[remote] relays` set, the host uses exactly those (settings spec).

### D3. Devices dial n0's other relays when the stored one fails

The phone first dials as today (stored relay). When that dial fails and the stored relay is one of
n0's default relays, it dials again with a relay map of n0's default relays and an address naming
all of them, so iroh can reach the host at whichever one it is homed. The welcome then stores the
host's current relay. A stored relay that is not n0's (the owner's own) is dialled alone, as
today. The desktop client does the same in `client.rs`.

Phase 1 (2026-12-04, `research/evidence/phone-scroll-lag/2026-12-04-multi-relay-dial.md`)
confirmed this against iroh 1.4.1 and a sandbox host on Singapore with a stand-in phone storing
Frankfurt: one dial with `RelayMode::Default` and an `EndpointAddr` naming all four n0 relays
(even with Singapore listed last) connected in 302 ms (328 ms with `clear_ip_transports()`,
369 ms with Singapore first), and `RemoteWelcome` returned Singapore. The stored-only control
timed out at 15,016 ms. Single-dial D3 therefore stands as written; the in-turn 5 s fallback
(518 ms best case, 24,512 ms worst case) is not needed.

In the 11-minute `relay-probe` stability check on 2026-12-04
(`research/evidence/phone-scroll-lag/2026-12-04-relay-probe-11m.log`), QAD IPv4 to Singapore
answered on all 26/26 reports (32–99 ms, avg 53 ms), so `preferred` stayed on Singapore today
(unlike 2026-11-16 when QAD to Singapore went unanswered). The 23 incremental reports between the
5-minute full reports still ran QAD-only probes without HTTPS, confirming D2 remains necessary
whenever a network drops or filters UDP QAD to the nearest relay.

Rejected: address lookup through n0's DNS (publishes the host's relay and addresses to a public
service; the pairing design left it out); pairing again (what the owner had to do).

### D4. Scroll timings in the phone's link log

When a drag ends (no batch for 1 s), the phone core notes one line in its link log:
`scroll batches=<n> answer_ms median=<m> max=<x> deepest=<d> path=<relayed|direct>`. Timings
only, no session, input or output. The project rule in `AGENTS.md` ("Its logs carry connection
events only") becomes "connection events and link timings only".

Rejected: a debug-build-only log (the owner runs the release app; the numbers matter there).

## Failure behaviour

- An answer that never comes: the batch counts as answered after 2 s (D1, as now).
- No relay answers the measure: iroh's default choice (D2).
- The fallback dial fails too: the phone's usual backoff and "Reconnecting" status.
- Switching relays drops connections that used the old one; devices reconnect through D3.

## Compatibility and rollback

No protocol or data change. An older phone with a newer host still works (it dials the stored
relay; if the host moved, it needs D3, as today). Rollback is the next patch release.

## Risks

- TCP connect time is not QUIC-over-relay time; both are one round trip to the same server, and
  the measured order matched the relayed pings (Singapore 40 ms connect, 92 ms relayed round trip
  between two endpoints; Frankfurt 190-340 ms, 400 ms).
- Batches in flight carry only lines the finger already moved, and at most one batch waits, so
  the agent stops at most one round trip after the finger.

## Open questions

Phase 1 settled D3 (single multi-relay dial works in ~302–369 ms; no in-turn fallback needed).
Before starting Phase 2, two audit findings on the scroll pacing path are surfaced for the owner:
(1) `send_scroll_batch` currently uses `Request::Usage {}` as the round-trip barrier, which can
block synchronously up to 15 s on the host when Codex/Claude account usage reads are due;
(2) `ScrollBatch` should track batch and open-terminal generation IDs alongside the 3-deep queue.
