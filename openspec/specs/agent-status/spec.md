# agent-status Specification

## Purpose
Tells the owner, for each agent session Headquarter launches, whether the agent is working, needs the owner, has finished (read or unread), or is inactive, using signals injected per launch and the session's terminal output.

## Requirements

### Requirement: Five session statuses
The system SHALL report every launched session as exactly one of: working, needs you, idle not read yet, idle (stored as working, needs-you, done-unread, done). A session whose agent is not running is stored as inactive and shown as inactive, or as starting while it waits to start with the host. When signals conflict, needs you SHALL take precedence over working, working over idle not read yet, and idle not read yet over idle.

#### Scenario: Permission request while working
- **WHEN** a session is working and the agent reports a permission request
- **THEN** the session's status becomes needs you

#### Scenario: Owner answers the request
- **WHEN** a session is needs you and the agent reports tool activity or a new prompt
- **THEN** the session's status becomes working

#### Scenario: Words shown
- **WHEN** a session's agent finishes a turn the owner has not seen
- **THEN** the sidebar, the rail tooltip and `hq ls` say "idle, not read yet", and `hq ls --json` still reports `done-unread`

#### Scenario: Agent not running
- **WHEN** a sidebar session's agent was quit and the host is not about to start it
- **THEN** the sidebar shows it as inactive and `hq ls` says "inactive"

### Requirement: Unread completion
The system SHALL mark a session idle not read yet when its agent completes a turn, and SHALL mark it idle only after the owner has seen it. An agent that stops without completing a turn, reporting idle rather than done, SHALL leave the session idle.

#### Scenario: Turn completes unattended
- **WHEN** the agent reports that a turn completed
- **THEN** the session's status becomes idle not read yet

#### Scenario: Owner looks at the session
- **WHEN** a session is idle not read yet and the owner interacts with it
- **THEN** the session's status becomes idle

#### Scenario: Codex starts a new conversation
- **WHEN** the owner has read a Codex session and types `/new`, and Codex reports working, then idle
- **THEN** the session's status is idle, not idle not read yet

### Requirement: Per-launch instrumentation only
The system SHALL pass any instrumentation (hooks, notify programs, status lines, session ids) to an agent through that launch's command-line arguments or environment, and SHALL NOT create, modify, or delete any agent configuration file.

#### Scenario: Claude session launched
- **WHEN** the owner launches a Claude Code session through the system
- **THEN** hooks and the session id are passed on the command line and no file under `~/.claude` or the project's `.claude/` changes

#### Scenario: Agent has no per-launch mechanism
- **WHEN** the owner launches an agent that accepts no per-launch instrumentation
- **THEN** the system launches it without instrumentation, derives status from terminal signals only, and writes no configuration file

### Requirement: Instrumentation never blocks the agent
The system's injected hook programs SHALL exit successfully, print nothing, and finish within one second whether or not the system is running.

#### Scenario: Probe not running
- **WHEN** an injected hook runs after the system has stopped listening
- **THEN** the hook exits with status 0 within one second without output, and the agent continues normally

### Requirement: Owner's own settings preserved
The system SHALL keep the owner's existing hooks, notify program, and status line working in sessions it launches.

#### Scenario: Owner has a custom status line
- **WHEN** the owner's Claude or Antigravity CLI settings define an enabled status line command and a session is launched through the system
- **THEN** the owner sees the same status line output as without the system

#### Scenario: Owner has a Codex notify program
- **WHEN** the owner's Codex configuration defines a notify program and a session is launched through the system
- **THEN** the owner's notify program still receives each turn-complete notification

### Requirement: Terminal signals
The system SHALL recognise status signals that agents emit in their terminal output (program-status, notification, and title sequences, and the bell) and SHALL pass the agent's output to the owner's terminal unchanged except for replies to support queries it answers itself.

#### Scenario: Agent sets a working title
- **WHEN** a launched agent emits a title sequence that indicates work in progress and no structured event says otherwise
- **THEN** the session's status becomes working

#### Scenario: Unrecognised sequence
- **WHEN** the agent emits an escape sequence the system does not recognise
- **THEN** the bytes reach the owner's terminal unchanged and the status does not change

### Requirement: No prompt or output persistence
The system SHALL NOT write prompt text, model output, or tool input values to any file, log, or store. Persisted session events SHALL contain only metadata: event kind, reason code, session id, working folder, tool name, agent, agent version, and timestamps.

#### Scenario: Prompt submitted
- **WHEN** a hook payload containing the owner's prompt is received
- **THEN** the recorded event contains the event kind and session id and does not contain the prompt text

#### Scenario: Malformed hook payload
- **WHEN** a hook delivers a payload that is not valid JSON or lacks a session id
- **THEN** the event is discarded with a metadata-only warning and the session's status is unchanged

### Requirement: Launched agents start as top-level sessions
The system SHALL launch every agent without the variables another agent sets for the commands it runs (its session id, child-session and sandbox markers), and SHALL keep every other variable of the environment it was started in.

#### Scenario: Headquarter started from inside Claude Code
- **WHEN** the host was started by a command run inside a Claude Code session and the owner launches a Claude session
- **THEN** the launched agent sees no `CLAUDE_CODE_CHILD_SESSION` or `CLAUDECODE` variable and saves its transcript

#### Scenario: Owner's agent settings
- **WHEN** the environment that started the host sets `CLAUDE_CODE_USE_BEDROCK`
- **THEN** the launched Claude session still receives it

### Requirement: Agents keep their native run mode
The system SHALL NOT pass options that change how an agent runs beyond its per-launch instrumentation, and SHALL launch Codex without configuration overrides.

#### Scenario: Codex with its shared background server
- **WHEN** the owner launches a Codex session through the system
- **THEN** Codex starts with no `-c` option, shows no embedded-mode warning, and its status is reported from OSC 7501

### Requirement: Inactive sessions
The system SHALL keep a sidebar session whose agent ends without the owner closing it (a quit from inside the agent, or an exit with an error) in the sidebar as inactive, SHALL keep a running session idle however long it waits, and SHALL start an inactive session's agent again only when the owner asks.

#### Scenario: Quit from inside
- **WHEN** the owner types `/exit` in a Claude Code session
- **THEN** the session stays in the sidebar as inactive and its agent's memory is freed

#### Scenario: Agent crashed
- **WHEN** a hosted agent exits with a non-zero code without the owner closing it
- **THEN** the session stays in the sidebar as inactive and is not restarted

#### Scenario: Waiting overnight
- **WHEN** a hosted session has been idle for twelve hours with its agent still running
- **THEN** its status is still idle

### Requirement: agy's artifact review
The system SHALL treat agy's report of an artifact waiting for review (`blocked`, kind permission, message "Approve plan") as the end of the turn, so the session shows unread until the owner looks, and SHALL keep agy's other blocked reports as needing the owner.

#### Scenario: A turn that leaves an artifact
- **WHEN** an agy turn ends and agy reports its artifact review
- **THEN** the session shows as done and unread, not needs you

#### Scenario: A real approval
- **WHEN** agy reports it is waiting for folder trust, a command approval, a question or sign-in
- **THEN** the session shows needs you

### Requirement: Status from the session's own conversation
The system SHALL change a Claude Code session's status, needs-you reason, and header details only from hook and status-line reports of that session's own conversation, and SHALL ignore reports from another conversation that carry the same session's launch environment. It SHALL follow the session to the conversation its own agent starts, including a resume that gives the conversation a new id and a `/clear` or `/compact` in place.

#### Scenario: A background Claude Code session waits
- **WHEN** a Claude Code process started by Claude Code's own daemon, with the session's launch environment, reports that it is waiting for input while the session works
- **THEN** the session stays working and its details are unchanged

#### Scenario: The owner clears the conversation
- **WHEN** the owner runs `/clear` in a session and Claude Code starts a new conversation in the same process
- **THEN** the session's status follows the new conversation's reports

#### Scenario: A resume with a new conversation id
- **WHEN** the host resumes a session and Claude Code continues it under a new conversation id
- **THEN** the session's status follows the reports of that new conversation

### Requirement: Background work beside the status
The system SHALL show "background" for a session at its prompt while work its agent started still runs (background agents, commands and monitors, from what the agent reports and the processes those commands started), with each kind's count and the newest agent's title in the session header, the Usage window and the phone's session header. Needs you SHALL always win, and an unknown or unreadable signal SHALL add nothing.

#### Scenario: Claude background work after the turn
- **WHEN** a Claude Code session ends its turn while a background agent and two background shell commands it started still run
- **THEN** its row says "background", and its header shows "1 agent" and "2 shells" with the agent's title

#### Scenario: Antigravity running subagents and background tasks
- **WHEN** an Antigravity CLI session reports running subagents or background tasks through its per-session status line
- **THEN** the host records those counts and the newest running subagent's role/name in the session's background work summary

#### Scenario: The commands end
- **WHEN** those commands' processes exit and the agent finishes
- **THEN** the row shows its age and glyph again

#### Scenario: Helpers are not background work
- **WHEN** a session at its prompt has MCP servers or other helper processes running
- **THEN** the row shows its age, not "background"

#### Scenario: Needs you during background work
- **WHEN** a session with background work asks for permission
- **THEN** it shows needs you

### Requirement: Plans to review
The system SHALL show "review" for an agy session whose turn ended with a plan to review, and SHALL clear it when agy reports the next state or a new prompt starts a turn. It SHALL not count as needs you and SHALL not notify.

#### Scenario: A plan to review
- **WHEN** an agy turn ends with "Approve plan"
- **THEN** the row says "review", the header names the plan to review, and nothing notifies

#### Scenario: Rejected
- **WHEN** the owner rejects the plan
- **THEN** the row shows its age again

### Requirement: Background and review sort with working
Inside each group and the ungrouped list, sessions showing "background" or "review" SHALL sort with working sessions, after those needing the owner.

#### Scenario: Background rises
- **WHEN** a session in a group shows "background" and another in the same group finished more recently
- **THEN** the "background" session is listed above the finished one

### Requirement: Background and review look apart from working
The system SHALL show "background" in its own colour with a stacked-layers mark, and "review" in another colour with a diamond, both still, both apart from working's colour and movement and readable at 4.5:1 on the sidebar and the open row in every theme. Themes made from a palette SHALL take the colours from its cyan and magenta, and a theme file MAY set them.

#### Scenario: Side by side
- **WHEN** one session works, one shows "background" and one shows "review" in the built-in dark theme
- **THEN** "working" is blue with moving dots, "background" is teal with the stacked-layers mark, and "review" is violet with a diamond

#### Scenario: A template
- **WHEN** the owner uses the Nord template
- **THEN** "background" is Nord's cyan and "review" is Nord's magenta, each readable on the sidebar and the open row

#### Scenario: A theme file sets them
- **WHEN** the owner's theme file sets `background_work` in its interface colours
- **THEN** "background" uses that colour, and "review" keeps the colour made from the palette

#### Scenario: Background work after the turn
- **WHEN** a session at its prompt has a background agent running
- **THEN** its row ends with "background" and the stacked-layers mark where other rows show their glyph

### Requirement: Status changes are logged
The host SHALL log each change of a session's status with the session id, the old and new state and its source (OSC 7501, a named hook, or output activity), and each outside link or unlink with the session id, pid and kind, and SHALL log no titles, input or output.

#### Scenario: A turn
- **WHEN** a hosted session goes from idle to working through a prompt hook and back through OSC 7501
- **THEN** the log has two status lines naming those sources, with ids and states only

#### Scenario: No change
- **WHEN** a session reports the status it already has
- **THEN** no line is logged

### Requirement: Questions before the chat starts
The system SHALL show a Codex session as needs you, with the reason Codex gives, while Codex reports a question it asks before its chat starts (folder trust, hooks to review, an update), whatever the chat reports meanwhile, and SHALL return to the chat's own status when Codex closes the question.

#### Scenario: Codex asks whether to trust the folder
- **WHEN** Codex starts in a folder it does not know and reports `blocked`, kind permission, for `startup/trust`
- **THEN** the session shows needs you

#### Scenario: The owner answers
- **WHEN** the owner answers and Codex clears `startup/trust`
- **THEN** the session is idle, with nothing unread

#### Scenario: Background work asks
- **WHEN** an agent reports `blocked` for a record that belongs to its background work
- **THEN** that report alone does not change the session's status

### Requirement: A Claude turn that ended stays ended
The system SHALL keep a Claude Code session idle, unread until seen, from the hook that ends its turn until its next prompt or its own next tool call, while background work it started still runs, even when Claude Code reports working meanwhile. When no background work is left and Claude Code still reports working, the session SHALL be working. Without that hook the session SHALL follow Claude Code's reports.

#### Scenario: A command left running
- **WHEN** a Claude Code turn ends, one background shell command still runs, and Claude Code reports working again
- **THEN** the session is idle, not read yet, and its row says "background"

#### Scenario: The command ends
- **WHEN** that command ends and Claude Code starts a turn about it
- **THEN** the session is working, and idle, not read yet, when that turn ends

#### Scenario: The owner types meanwhile
- **WHEN** the owner sends a prompt while the command still runs
- **THEN** the session is working

#### Scenario: A background agent's own tool calls
- **WHEN** a background agent runs tools after the main turn ended
- **THEN** the row still says "background"

#### Scenario: A background agent asks
- **WHEN** a background agent needs a permission after the main turn ended, and the owner answers
- **THEN** the session shows needs you, then "background" again

### Requirement: Background work while working
The system SHALL show a working session's running background work beside "working", as a mark in its sidebar row and as each kind's count in the session header. It SHALL NOT change the session's status, its order, its unread state or any notification because of it, and an unknown or unreadable signal SHALL add nothing.

#### Scenario: Busy with a command left running
- **WHEN** a session works on a new prompt while a background shell command it started earlier still runs
- **THEN** its row shows the background mark beside "working", and its header shows "1 shell"

#### Scenario: Narrow window
- **WHEN** the window is too narrow for the whole session header
- **THEN** the header's other details make room for the counts in their usual order, and words that still do not fit end in "…"

#### Scenario: The command ends first
- **WHEN** the last background command ends while the session is still working
- **THEN** the mark goes and the row says "working" as before

#### Scenario: Needs you
- **WHEN** a session with background work asks for permission
- **THEN** it shows needs you without the background mark

#### Scenario: Nothing reported
- **WHEN** a session works and its agent reports no background work
- **THEN** its row says "working" without a mark

### Requirement: Each background task counted once
The system SHALL count a Claude Code background command as a shell and a monitor as a monitor, never also as an agent, by the id Claude Code gives the task in its hooks and its status reports, whichever arrives first. It SHALL follow a task reported without an id by its processes, and SHALL NOT store or log the id.

#### Scenario: One background shell
- **WHEN** Claude Code starts one background shell command and also reports it in a status record of its own
- **THEN** the session's background work is one shell and no agent

#### Scenario: An agent and a monitor
- **WHEN** Claude Code runs one background agent and one monitor
- **THEN** the session's background work is one agent and one monitor, with the agent's title

#### Scenario: The report comes before the hook
- **WHEN** a task's status record arrives before the hook that names it a shell
- **THEN** once the hook arrives the task counts as one shell and no agent

#### Scenario: Moved to the background
- **WHEN** a command that started in the foreground is moved to the background and Claude Code gives it an id
- **THEN** it counts as one shell and no agent

#### Scenario: No id
- **WHEN** the hook for a background command carries no task id
- **THEN** the command counts as one shell until its processes have ended

### Requirement: A compaction does not end the turn
The system SHALL keep a Claude Code session's status when Claude Code compacts its conversation, whether Claude Code does it by itself or the owner runs `/compact`, and SHALL take the end of a turn or of a `/compact` only from Claude Code's own report of it. It SHALL still follow the session to the conversation the compaction continues in.

#### Scenario: Claude compacts in the middle of a turn
- **WHEN** Claude Code compacts its context by itself while it works on a prompt
- **THEN** the session stays working until that turn ends

#### Scenario: The turn ends right after a compaction
- **WHEN** that turn ends without another tool call
- **THEN** the session is idle, not read yet

#### Scenario: The owner compacts
- **WHEN** the owner runs `/compact` at the prompt and it finishes while they look at another session
- **THEN** the session is working until Claude Code reports it done, then idle, not read yet

#### Scenario: Background work is left
- **WHEN** the owner runs `/compact` while a command an earlier turn left running still runs
- **THEN** the session's row still says "background"
