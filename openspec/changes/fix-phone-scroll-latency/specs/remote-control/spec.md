## ADDED Requirements

### Requirement: The host homes on the nearest relay
When `[remote] relays` is empty, the host SHALL measure n0's relays itself and use the one that answers fastest, SHALL measure again every 10 minutes and when its relay has been unreachable for 30 seconds, and SHALL switch only to a relay that answers in under two thirds of the current one's time or when the current one does not answer.

#### Scenario: A network that drops the UDP probe to one relay
- **WHEN** the host starts on a network where n0's Singapore relay answers a TCP connect in 40 ms and the others in 190 ms or more
- **THEN** the host's relay is Singapore, `hq remote status` names it, and it stays there across the 5-minute checks

#### Scenario: No relay answers
- **WHEN** none of n0's relays answers the host's measure
- **THEN** the host uses n0's relays as iroh chooses and measures again at the next check

#### Scenario: Own relays set
- **WHEN** `[remote] relays` names the owner's own relay
- **THEN** the host uses that relay and no other, and does not measure n0's

### Requirement: A paired device finds a host whose relay changed
When a paired phone or computer cannot reach its host through the relay it stored, and that relay is one of n0's, it SHALL try n0's other relays and, once connected, store the host's current relay from the welcome.

#### Scenario: The host moved from Frankfurt to Singapore
- **WHEN** a phone stored Frankfurt and the host now uses Singapore
- **THEN** the phone connects within 15 seconds without pairing again, and its next connection dials Singapore first

#### Scenario: An own relay
- **WHEN** the stored relay is the owner's own relay and it does not reach the host
- **THEN** the device dials only that relay and keeps reconnecting, as today

## MODIFIED Requirements

### Requirement: Remote control logs without content
The system SHALL log remote control events (turned on or off, the relay chosen with its measured time, paired, connected with its path, disconnected, refused, failed pairing) without secrets, keys, typed input or terminal output.

#### Scenario: A phone types
- **WHEN** a paired phone types a prompt into a session
- **THEN** the host log records the connection but not the text

#### Scenario: The relay is chosen
- **WHEN** the host chooses or switches its relay
- **THEN** the host log has one line with the relay's URL, its time, and the other relays' times
