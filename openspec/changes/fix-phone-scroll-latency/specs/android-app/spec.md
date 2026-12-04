## ADDED Requirements

### Requirement: Scroll updates without waiting on each answer
While the owner drags a full-screen agent on the phone, the phone SHALL send scroll batches without waiting for the answer to each one: up to three unanswered batches while the agent's output since the oldest of them stays under 16 KB, and one at a time otherwise.

#### Scenario: Claude Code over a relay
- **WHEN** the owner drags a Claude Code session in fullscreen mode over n0's relay, and Claude Code answers each batch with under 16 KB of output
- **THEN** a new batch leaves the phone while up to two earlier ones are still unanswered, and the conversation stops within one round trip of the finger

#### Scenario: An agent that repaints heavily
- **WHEN** the agent sends 16 KB or more of output after the oldest unanswered batch
- **THEN** the next batch waits for that batch's answer, and the link stays connected

#### Scenario: An answer that never comes
- **WHEN** a batch has had no answer for 2 seconds
- **THEN** it no longer counts as unanswered and the drag goes on

### Requirement: The phone logs scroll timings
When a drag on a full-screen agent ends, the phone SHALL log one line with the number of batches, the median and longest time to their answers, the most batches unanswered at once, and the path, and SHALL NOT log session names, typed input or terminal output.

#### Scenario: A drag over the relay
- **WHEN** the owner drags a Claude Code session for ten seconds and lets go
- **THEN** about a second later the phone's log has one scroll line with those numbers and no content
