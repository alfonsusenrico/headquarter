//! Per-agent launch instrumentation and signal interpretation.
//!
//! Every instrument is passed on the launched agent's command line. Agent
//! configuration files are only ever read (to keep the owner's own status line
//! working), never written.

pub mod agy;
pub mod claude;
pub mod codex;
pub mod hook;

use std::path::Path;

use crate::event::{Agent, EventKind, NeedsReason, Source};
use crate::scanner::{ProgramState, TerminalSignal};

/// Variables an agent sets for the commands it runs, marking them as part of its own
/// session. When Headquarter itself was started from inside an agent, the host
/// inherits them, and an agent it launches would act as that session's child: Claude
/// Code turns transcript saving off ("inherited CLAUDE_CODE_CHILD_SESSION marker"),
/// Codex believes it runs in a sandbox. They are removed from every launch; the
/// agents' own settings variables are kept. Names read from claude 2.1.304 (the
/// variables it sets for its shells and drops for its own background process) and
/// codex 0.163.0.
pub const PARENT_SESSION_MARKERS: &[&str] = &[
    "AI_AGENT",
    "CLAUDECODE",
    "CLAUDE_CODE_BRIDGE_SESSION_ID",
    "CLAUDE_CODE_CHILD_SESSION",
    "CLAUDE_CODE_CHROME_MCP_ORG_DENIED",
    "CLAUDE_CODE_ENTRYPOINT",
    "CLAUDE_CODE_EVAL_INTERVIEW_SESSION",
    "CLAUDE_CODE_EXECPATH",
    "CLAUDE_CODE_HOST_WORKTREE",
    "CLAUDE_CODE_HOST_WORKTREE_FENCE",
    "CLAUDE_CODE_MESSAGING_SOCKET",
    "CLAUDE_CODE_MESSAGING_TOKEN",
    "CLAUDE_CODE_SESSION_ATTENDED",
    "CLAUDE_CODE_SESSION_ID",
    "CLAUDE_EFFORT",
    "CLAUDE_PID",
    "CODEX_SANDBOX",
    "CODEX_SANDBOX_NETWORK_DISABLED",
    "CODEX_THREAD_ID",
    "CODEX_TOOL_CALL_ID",
];

/// Which conversation a launched agent opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Conversation<'a> {
    /// A new conversation; `id` is used by agents that accept a chosen id (Claude).
    New { id: &'a str },
    /// Continue the agent's own conversation `id`; when unknown, Claude Code opens its picker
    /// and the others start a new conversation.
    Resume(Option<&'a str>),
}

pub struct LaunchContext<'a> {
    /// Executable providing the `hook-forward` and `hook-statusline` subcommands.
    pub helper_exe: &'a Path,
    /// Socket that `hook-forward` delivers hook payloads to.
    pub hook_socket: &'a Path,
    pub conversation: Conversation<'a>,
    /// Whether Headquarter's terminal is light or dark, when the app has said
    /// (fix-light-theme-contrast D2).
    pub background: Option<crate::background::Background>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchSpec {
    pub program: String,
    pub args: Vec<String>,
    /// Whether the agent reports turns through structured events.
    pub structured: bool,
}

/// The owner's own settings that launch instrumentation must keep working.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OwnerSettings {
    pub claude_status_line: Option<String>,
    /// The theme the owner set in Claude Code itself, which Headquarter leaves alone.
    pub claude_theme: Option<String>,
    /// The status line the owner set in Antigravity CLI, chained by Headquarter's wrapper.
    pub agy_status_line: Option<agy::AgyStatusLine>,
}

impl OwnerSettings {
    /// Reads the owner's settings for a session in `cwd`. Read-only.
    pub fn discover(cwd: &Path) -> OwnerSettings {
        OwnerSettings {
            claude_status_line: claude::owner_status_line(cwd),
            claude_theme: claude::owner_theme(cwd),
            agy_status_line: agy::owner_status_line(cwd),
        }
    }
}

pub fn launch_spec(agent: Agent, ctx: &LaunchContext<'_>, owner: &OwnerSettings) -> LaunchSpec {
    (agent.spec().launch)(ctx, owner)
}

/// The keys that close an agent from its own interface, in order, as observed in each
/// agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CloseKeys {
    /// Stops a running turn; sent only while the session is working.
    pub interrupt: &'static [u8],
    /// Sent before clearing, to dismiss anything covering the prompt.
    pub dismiss: &'static [u8],
    /// Clears unsent text in the prompt without leaving the agent.
    pub clear: &'static [u8],
    /// Commands typed and entered one after another.
    pub exit: &'static [&'static str],
}

/// One Ctrl-C on an empty Codex prompt quits it and leaves its commands running, and
/// Ctrl-C does not clear agy's prompt, so both clear with Ctrl-U. Codex's `/stop` ends
/// the background commands its shared server would otherwise keep running.
pub fn close_keys(agent: Agent) -> CloseKeys {
    agent.spec().close_keys
}

/// Whether `status` shows that `agent` itself reports: its chat's own record, or a question
/// it asks before the chat starts. Records of background work do not count.
pub fn is_own_report(agent: Agent, status: &crate::scanner::ProgramStatus) -> bool {
    status.id.is_none() || (agent == Agent::Codex && codex::is_startup_question(status))
}

/// Interprets a terminal signal for `agent`. Signal text is inspected here and
/// discarded; only the resulting event kind leaves this function.
pub fn terminal_event(agent: Agent, signal: &TerminalSignal) -> Option<(Source, EventKind)> {
    if let TerminalSignal::ProgramStatus(status) = signal {
        if agent == Agent::Codex && codex::is_startup_question(status) {
            return Some((Source::ProgramStatus, codex::startup_event(status)));
        }
        if status.id.is_some() {
            return None;
        }
        let event = match status.state {
            ProgramState::Working => EventKind::ToolActivity,
            // agy's optional artifact review comes after the turn has ended.
            ProgramState::Blocked if agent == Agent::Agy && agy::is_artifact_review(status) => {
                EventKind::TurnComplete
            }
            ProgramState::Blocked => {
                EventKind::NeedsInput(status.kind.unwrap_or(NeedsReason::Unknown))
            }
            ProgramState::Done => EventKind::TurnComplete,
            ProgramState::Error => EventKind::TurnFailed,
            // Every agent ends a turn with done (Codex since 0.164.0); idle is a stop with
            // nothing to read, such as Codex's `/new` (fix-codex-new-unread D1).
            ProgramState::Idle => EventKind::Interrupted,
            // Clearing the root record clears every record (Program Status 0.4).
            ProgramState::Clear if agent == Agent::Codex => EventKind::StartupQuestionClosed,
            ProgramState::Clear => return None,
        };
        return Some((Source::ProgramStatus, event));
    }
    match agent {
        Agent::Codex => codex::terminal_event(signal),
        Agent::Claude | Agent::Agy => None,
    }
}

/// Quotes `value` for a POSIX shell, for hook commands that agents run through `sh`.
pub fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', r"'\''"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scanner::ProgramStatus;

    #[test]
    fn shell_quote_handles_single_quotes() {
        assert_eq!(shell_quote("a b"), "'a b'");
        assert_eq!(shell_quote("it's"), r"'it'\''s'");
    }

    #[test]
    fn program_status_maps_for_every_agent() {
        let blocked = TerminalSignal::ProgramStatus(ProgramStatus {
            state: ProgramState::Blocked,
            kind: Some(NeedsReason::Question),
            id: None,
            message: None,
            title: None,
        });
        for agent in Agent::ALL {
            assert_eq!(
                terminal_event(agent, &blocked),
                Some((
                    Source::ProgramStatus,
                    EventKind::NeedsInput(NeedsReason::Question)
                ))
            );
        }
    }

    #[test]
    fn codex_startup_questions_need_the_owner_until_closed() {
        let report = |bytes: &str| {
            crate::scanner::Scanner::new()
                .feed(bytes.as_bytes())
                .remove(0)
        };
        let event = |agent, bytes: &str| terminal_event(agent, &report(bytes));
        // As Codex 0.180.0 sent it on 2026-12-29.
        let trust = "\x1b]7501;state=blocked:app=codex:kind=permission:id=startup/trust\x1b\\";
        let update = "\x1b]7501;state=blocked:app=codex:kind=question:id=startup/update\x1b\\";
        let closed = "\x1b]7501;state=clear:id=startup/trust\x1b\\";
        let open = |reason| Some((Source::ProgramStatus, EventKind::StartupQuestion(reason)));
        assert_eq!(event(Agent::Codex, trust), open(NeedsReason::Permission));
        assert_eq!(event(Agent::Codex, update), open(NeedsReason::Question));
        for clear in [closed, "\x1b]7501;state=clear\x1b\\"] {
            assert_eq!(
                event(Agent::Codex, clear),
                Some((Source::ProgramStatus, EventKind::StartupQuestionClosed))
            );
        }
        let background = "\x1b]7501;state=blocked:kind=permission:id=a8d59\x1b\\";
        for agent in Agent::ALL {
            assert_eq!(event(agent, background), None, "background work's record");
        }
        assert_eq!(event(Agent::Claude, trust), None, "only Codex uses it");
    }

    #[test]
    fn only_done_ends_a_turn_and_idle_is_a_stop_for_every_agent() {
        let state = |state| {
            TerminalSignal::ProgramStatus(ProgramStatus {
                state,
                kind: None,
                id: None,
                message: None,
                title: None,
            })
        };
        for agent in Agent::ALL {
            assert_eq!(
                terminal_event(agent, &state(ProgramState::Done)),
                Some((Source::ProgramStatus, EventKind::TurnComplete))
            );
            assert_eq!(
                terminal_event(agent, &state(ProgramState::Idle)),
                Some((Source::ProgramStatus, EventKind::Interrupted)),
                "{agent}"
            );
        }
    }

    /// Codex 0.166.0's `/new`: working, then idle (research/evidence/codex-new/).
    #[test]
    fn codex_new_after_a_read_turn_leaves_nothing_unread() {
        let mut status = crate::status::SessionTracker::new(true, Default::default(), 0);
        let (_, ready) = terminal_event(Agent::Codex, &state_of(ProgramState::Idle)).unwrap();
        status.apply(ready, 1);
        // The owner types a message.
        status.apply(EventKind::Seen, 2);
        for (signal, at) in [(ProgramState::Working, 2), (ProgramState::Done, 3)] {
            let (_, event) = terminal_event(Agent::Codex, &state_of(signal)).unwrap();
            status.apply(event, at);
        }
        assert_eq!(
            status.status(),
            crate::status::Status::DoneUnread,
            "a finished turn is unread"
        );
        status.apply(EventKind::Seen, 4);
        assert_eq!(status.status(), crate::status::Status::Done);
        for (signal, at) in [(ProgramState::Working, 5), (ProgramState::Idle, 6)] {
            let (_, event) = terminal_event(Agent::Codex, &state_of(signal)).unwrap();
            status.apply(event, at);
        }
        assert_eq!(
            status.status(),
            crate::status::Status::Done,
            "/new leaves nothing to read"
        );
    }

    fn state_of(state: ProgramState) -> TerminalSignal {
        TerminalSignal::ProgramStatus(ProgramStatus {
            state,
            kind: None,
            id: None,
            message: None,
            title: None,
        })
    }

    #[test]
    fn agy_artifact_review_ends_the_turn_and_real_waits_need_the_owner() {
        let blocked = |message: &str| {
            TerminalSignal::ProgramStatus(ProgramStatus {
                state: ProgramState::Blocked,
                kind: Some(NeedsReason::Permission),
                id: None,
                message: Some(crate::scanner::Message(message.into())),
                title: None,
            })
        };
        // "Approve plan" and "Trust this folder?", base64 as agy 1.4.7 sends them.
        let review = blocked("QXBwcm92ZSBwbGFu");
        let trust = blocked("VHJ1c3QgdGhpcyBmb2xkZXI/");
        assert_eq!(
            terminal_event(Agent::Agy, &review),
            Some((Source::ProgramStatus, EventKind::TurnComplete))
        );
        assert_eq!(
            terminal_event(Agent::Agy, &trust),
            Some((
                Source::ProgramStatus,
                EventKind::NeedsInput(NeedsReason::Permission)
            ))
        );
        // Only agy's own report means that.
        assert_eq!(
            terminal_event(Agent::Claude, &review),
            Some((
                Source::ProgramStatus,
                EventKind::NeedsInput(NeedsReason::Permission)
            ))
        );
    }

    #[test]
    fn child_program_status_records_are_ignored() {
        let child = TerminalSignal::ProgramStatus(ProgramStatus {
            state: ProgramState::Done,
            kind: None,
            id: Some("task".into()),
            message: None,
            title: None,
        });
        assert_eq!(terminal_event(Agent::Claude, &child), None);
    }
}
