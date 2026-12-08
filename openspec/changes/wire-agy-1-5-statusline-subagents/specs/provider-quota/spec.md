## MODIFIED Requirements

### Requirement: Account behind the limits
The system SHALL show, with each agent's usage, whether its limits belong to a subscription and which plan, an API key, or a cloud provider, when the agent reports it, and SHALL keep no other account detail.

#### Scenario: Claude on a Max subscription
- **WHEN** `claude auth status` reports a claude.ai login with subscription type "max"
- **THEN** Claude's usage details, ring tooltip and `hq usage` say "Max plan"

#### Scenario: Codex with an API key
- **WHEN** Codex's `account/read` reports an API key account
- **THEN** Codex's usage says "API key"

#### Scenario: Antigravity subscription tier from status line
- **WHEN** a hosted Antigravity CLI session reports `plan_tier` and `quota` buckets in its status line
- **THEN** Antigravity's usage shows the reported windows and subscription tier without storing or logging the owner's email

#### Scenario: Agent reports no account
- **WHEN** an agent offers no account information
- **THEN** its usage shows no account words

#### Scenario: Personal details dropped
- **WHEN** an account answer includes the owner's email
- **THEN** the email is not stored, logged, sent to clients or shown
