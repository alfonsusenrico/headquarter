//! Work an agent keeps running after its turn, and plans it left for review
//! (add-background-work-status D6, D7). Read from what the agent reports and the processes its
//! background commands started; nothing is guessed from the rest of its process tree.

use std::collections::{HashMap, HashSet};

use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::adapters::agy;
use crate::event::Agent;
use crate::scanner::{ProgramState, ProgramStatus};

/// What still runs in the background, as clients show it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackgroundWork {
    /// Background agents working now.
    #[serde(default)]
    pub agents: u16,
    /// Background shell commands still running.
    #[serde(default)]
    pub commands: u16,
    /// Monitors still watching a command.
    #[serde(default)]
    pub monitors: u16,
    /// The newest working agent's task, as the agent titled it. Display only: never
    /// written to the index or the log.
    #[serde(default)]
    pub agent_title: Option<String>,
}

impl BackgroundWork {
    pub fn is_empty(&self) -> bool {
        self.agents == 0 && self.commands == 0 && self.monitors == 0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Command,
    Monitor,
}

/// A background command or monitor that still runs.
#[derive(Debug)]
struct Task {
    kind: Kind,
    /// The id Claude Code gives it in the hook's response and in its status record.
    id: Option<String>,
    /// The processes it started; empty when it is followed by its record alone.
    pids: Vec<u32>,
}

/// One session's background work and review flag.
#[derive(Debug, Default)]
pub struct WorkTracker {
    /// Working background agents by record id, oldest first, with their titles.
    agents: Vec<(String, Option<String>)>,
    /// Background calls started but not answered yet: the processes that ran before.
    pending: HashMap<String, (Kind, HashSet<u32>)>,
    running: Vec<Task>,
    /// What each task id a hook named is, until its record is cleared: Claude Code reports
    /// commands and monitors in the same records as agents (show-background-while-working
    /// D3). In memory only.
    named: HashMap<String, Kind>,
    /// Named tasks whose processes have ended before their record was cleared.
    ended: HashSet<String>,
    /// Sub-agents found outside the terminal (Codex rollouts, agy statusLine).
    subagents: u16,
    /// Display-only title of the newest running external/reported sub-agent (agy statusLine).
    subagent_title: Option<String>,
    /// Running background tasks reported by the agent itself (agy `task_count`).
    reported_tasks: u16,
    review: bool,
}

impl WorkTracker {
    /// Takes in a status report. Returns whether anything shown changed.
    pub fn program_status(&mut self, agent: Agent, status: &ProgramStatus) -> bool {
        let before = (self.summary(), self.review);
        match &status.id {
            // Claude Code reports each background agent as a child record, and by 2.1.358 each
            // background command and monitor too.
            Some(id) if self.named.contains_key(id) => {
                if status.state == ProgramState::Working {
                    self.follow_record(id);
                } else {
                    self.named.remove(id);
                    self.ended.remove(id);
                    self.running.retain(|task| task.id.as_ref() != Some(id));
                }
            }
            Some(id) => match status.state {
                ProgramState::Working => {
                    let title = status.title.as_ref().and_then(|title| decode(&title.0));
                    match self.agents.iter_mut().find(|(known, _)| known == id) {
                        Some(entry) => entry.1 = title.or(entry.1.take()),
                        None => self.agents.push((id.clone(), title)),
                    }
                }
                _ => self.agents.retain(|(known, _)| known != id),
            },
            None => {
                // A plan to review lasts until the agent reports anything else.
                self.review = agent == Agent::Agy && agy::is_artifact_review(status);
                // Clearing the root record clears every record (Program Status 0.4).
                if status.state == ProgramState::Clear {
                    self.agents.clear();
                    self.pending.clear();
                    self.named.clear();
                    self.ended.clear();
                    self.running.retain(|task| !task.pids.is_empty());
                }
            }
        }
        before != (self.summary(), self.review)
    }

    /// Takes in a Claude Code hook payload; `children` lists the agent's processes now and
    /// is called only for background calls. Returns whether anything shown changed.
    pub fn hook(&mut self, raw: &Value, children: impl FnOnce() -> HashSet<u32>) -> bool {
        let event = raw.get("hook_event_name").and_then(Value::as_str);
        match event {
            Some("Stop" | "StopFailure" | "Interrupt" | "SessionEnd") => {
                self.pending.clear();
                return false;
            }
            Some("SessionStart")
                if matches!(
                    raw.get("source").and_then(Value::as_str),
                    Some("clear" | "compact" | "resume" | "fork")
                ) =>
            {
                self.pending.clear();
                return false;
            }
            _ => {}
        }
        let named = (event == Some("PostToolUse"))
            .then(|| named_task(raw))
            .flatten();
        let Some(kind) = background_kind(raw).or(named.map(|(kind, _)| kind)) else {
            return false;
        };
        let Some(call) = raw.get("tool_use_id").and_then(Value::as_str) else {
            return false;
        };
        match event {
            Some("PreToolUse") => {
                self.pending.insert(call.to_owned(), (kind, children()));
                false
            }
            Some("PostToolUse") => {
                let before = self.summary();
                let started: Vec<u32> = match self.pending.remove(call) {
                    Some((_, before)) => children().difference(&before).copied().collect(),
                    None => Vec::new(),
                };
                self.start(kind, named.map(|(_, id)| id), started);
                before != self.summary()
            }
            Some("PostToolUseFailure") => {
                self.pending.remove(call);
                false
            }
            _ => false,
        }
    }

    /// A background call was answered. Its record may have come first, taken for an agent's.
    fn start(&mut self, kind: Kind, id: Option<&str>, pids: Vec<u32>) {
        let reported = id.is_some_and(|id| {
            self.named.insert(id.to_owned(), kind);
            let known = self.agents.len();
            self.agents.retain(|(agent, _)| agent != id);
            self.agents.len() != known
        });
        // Without processes or a record there is nothing that would end it.
        if reported || !pids.is_empty() {
            self.running.push(Task {
                kind,
                id: id.map(str::to_owned),
                pids,
            });
        }
    }

    /// The record of a task a hook has named says it runs. One whose processes have ended
    /// is over, whatever a late record says.
    fn follow_record(&mut self, id: &str) {
        let Some(&kind) = self.named.get(id) else {
            return;
        };
        if self.ended.contains(id)
            || self
                .running
                .iter()
                .any(|task| task.id.as_deref() == Some(id))
        {
            return;
        }
        self.running.push(Task {
            kind,
            id: Some(id.to_owned()),
            pids: Vec::new(),
        });
    }

    /// Drops commands whose processes have all exited. Returns whether anything changed.
    pub fn prune(&mut self, alive: impl Fn(u32) -> bool) -> bool {
        let before = self.running.len();
        let ended = &mut self.ended;
        self.running.retain(|task| {
            let runs = task.pids.is_empty() || task.pids.iter().any(|pid| alive(*pid));
            if let (false, Some(id)) = (runs, &task.id) {
                ended.insert(id.clone());
            }
            runs
        });
        before != self.running.len()
    }

    /// Sub-agents found from the agent's own files (Codex). Returns whether it changed.
    pub fn set_subagents(&mut self, count: u16) -> bool {
        let changed = self.subagents != count;
        self.subagents = count;
        changed
    }

    /// Running subagents and asynchronous background tasks reported by agy's statusLine.
    /// Returns whether what clients show changed.
    pub fn set_agy_work(&mut self, subagents: u16, title: Option<String>, tasks: u16) -> bool {
        let before = self.summary();
        self.subagents = subagents;
        self.subagent_title = (subagents > 0).then_some(title).flatten();
        self.reported_tasks = tasks;
        before != self.summary()
    }

    /// Whether any command is still followed, so the host knows to keep checking.
    pub fn follows_processes(&self) -> bool {
        self.running.iter().any(|task| !task.pids.is_empty())
    }

    /// Every process followed for a background command.
    pub fn followed_processes(&self) -> Vec<u32> {
        self.running
            .iter()
            .flat_map(|task| task.pids.iter().copied())
            .collect()
    }

    pub fn summary(&self) -> BackgroundWork {
        let count = |kind| {
            let total = self.running.iter().filter(|task| task.kind == kind).count();
            u16::try_from(total).unwrap_or(u16::MAX)
        };
        BackgroundWork {
            agents: u16::try_from(self.agents.len())
                .unwrap_or(u16::MAX)
                .saturating_add(self.subagents),
            commands: count(Kind::Command).saturating_add(self.reported_tasks),
            monitors: count(Kind::Monitor),
            agent_title: self
                .agents
                .iter()
                .rev()
                .find_map(|(_, title)| title.clone())
                .or_else(|| self.subagent_title.clone()),
        }
    }

    pub fn review(&self) -> bool {
        self.review
    }
}

/// The background command or monitor an answered call started, with the id Claude Code gave
/// it. A command that began in the foreground and was moved to the background has one too.
/// Only the id is read from the response.
fn named_task(raw: &Value) -> Option<(Kind, &str)> {
    let (kind, key) = match raw.get("tool_name").and_then(Value::as_str)? {
        "Monitor" => (Kind::Monitor, "taskId"),
        "Bash" => (Kind::Command, "backgroundTaskId"),
        _ => return None,
    };
    let id = raw.get("tool_response")?.get(key)?.as_str()?;
    (!id.is_empty()).then_some((kind, id))
}

/// Whether a hook payload announces a background call. The host lists the agent's processes
/// for it, so it has to be taken in before the call starts its own.
pub fn announces_background(raw: &str) -> bool {
    serde_json::from_str::<Value>(raw).is_ok_and(|raw| {
        raw.get("hook_event_name").and_then(Value::as_str) == Some("PreToolUse")
            && background_kind(&raw).is_some()
    })
}

/// A background Bash call or a Monitor call; anything else is not followed.
fn background_kind(raw: &Value) -> Option<Kind> {
    match raw.get("tool_name").and_then(Value::as_str)? {
        "Monitor" => Some(Kind::Monitor),
        "Bash" => raw
            .get("tool_input")
            .and_then(|input| input.get("run_in_background"))
            .and_then(Value::as_bool)
            .filter(|background| *background)
            .map(|_| Kind::Command),
        _ => None,
    }
}

/// A title as Claude Code sends it: base64 text, cut to one short line.
fn decode(title: &str) -> Option<String> {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(title.trim())
        .ok()?;
    let text = String::from_utf8(bytes).ok()?;
    let line: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let short: String = line.chars().take(80).collect();
    (!short.is_empty()).then_some(short)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::scanner::Message;

    fn report(state: ProgramState, id: Option<&str>, title: Option<&str>) -> ProgramStatus {
        ProgramStatus {
            state,
            kind: None,
            id: id.map(str::to_owned),
            message: None,
            title: title.map(|title| Message(title.to_owned())),
        }
    }

    #[test]
    fn background_agents_follow_their_child_records() {
        // As Claude Code 2.1.312 sent them (evidence/add-background-work-status/claude-bg-agent).
        let mut work = WorkTracker::default();
        let title = "QmFja2dyb3VuZCBzbGVlcCB0YXNr"; // "Background sleep task"
        assert!(work.program_status(
            Agent::Claude,
            &report(ProgramState::Working, Some("a8d59"), Some(title))
        ));
        assert!(!work.program_status(Agent::Claude, &report(ProgramState::Done, None, None)));
        let summary = work.summary();
        assert_eq!(summary.agents, 1);
        assert_eq!(
            summary.agent_title.as_deref(),
            Some("Background sleep task")
        );
        assert!(work.program_status(
            Agent::Claude,
            &report(ProgramState::Clear, Some("a8d59"), None)
        ));
        assert!(work.summary().is_empty());
    }

    #[test]
    fn a_cleared_root_clears_every_agent() {
        let mut work = WorkTracker::default();
        work.program_status(
            Agent::Claude,
            &report(ProgramState::Working, Some("a"), None),
        );
        work.program_status(
            Agent::Claude,
            &report(ProgramState::Working, Some("b"), None),
        );
        assert_eq!(work.summary().agents, 2);
        work.program_status(Agent::Claude, &report(ProgramState::Clear, None, None));
        assert_eq!(work.summary().agents, 0);
    }

    #[test]
    fn only_the_start_of_a_background_call_is_announced() {
        let call = |event: &str, tool: &str, background: bool| {
            json!({"hook_event_name": event, "tool_name": tool, "tool_use_id": "t",
                "tool_input": {"command": "x", "run_in_background": background}})
            .to_string()
        };
        assert!(announces_background(&call("PreToolUse", "Bash", true)));
        assert!(announces_background(&call("PreToolUse", "Monitor", false)));
        assert!(!announces_background(&call("PreToolUse", "Bash", false)));
        assert!(!announces_background(&call("PreToolUse", "Read", true)));
        assert!(!announces_background(&call("PostToolUse", "Bash", true)));
        assert!(!announces_background("not json"));
    }

    #[test]
    fn background_commands_are_their_processes() {
        let mut work = WorkTracker::default();
        let pre = json!({"hook_event_name": "PreToolUse", "tool_name": "Bash", "tool_use_id": "t1",
            "tool_input": {"command": "x", "run_in_background": true}});
        let post = json!({"hook_event_name": "PostToolUse", "tool_name": "Bash", "tool_use_id": "t1",
            "tool_input": {"command": "x", "run_in_background": true}});
        // An MCP server (10) runs throughout; the call starts a shell (20) and its child (21).
        assert!(!work.hook(&pre, || HashSet::from([10])));
        assert!(work.hook(&post, || HashSet::from([10, 20, 21])));
        assert_eq!(work.summary().commands, 1);
        assert!(work.follows_processes());
        assert!(
            !work.prune(|pid| pid == 21),
            "one of its processes still runs"
        );
        assert!(work.prune(|pid| pid == 10), "only the MCP server is left");
        assert!(work.summary().is_empty());
    }

    fn call(event: &str, tool: &str, call: &str, background: bool, id: Option<&str>) -> Value {
        let mut raw = json!({"hook_event_name": event, "tool_name": tool, "tool_use_id": call,
            "tool_input": {"command": "x", "run_in_background": background}});
        if let Some(id) = id {
            let key = if tool == "Monitor" {
                "taskId"
            } else {
                "backgroundTaskId"
            };
            raw["tool_response"] = json!({ key: id });
        }
        raw
    }

    const TITLE: &str = "QmFja2dyb3VuZCBzbGVlcCB0YXNr"; // "Background sleep task"

    /// Claude Code 2.1.358 reports a background command in a record of its own too.
    fn record(work: &mut WorkTracker, state: ProgramState, id: &str) -> bool {
        work.program_status(Agent::Claude, &report(state, Some(id), Some(TITLE)))
    }

    #[test]
    fn a_background_command_is_one_shell_in_either_order() {
        let pre = call("PreToolUse", "Bash", "t1", true, None);
        let post = call("PostToolUse", "Bash", "t1", true, Some("b1"));
        let one_shell = BackgroundWork {
            commands: 1,
            ..BackgroundWork::default()
        };

        let mut hook_first = WorkTracker::default();
        hook_first.hook(&pre, || HashSet::from([10]));
        assert!(hook_first.hook(&post, || HashSet::from([10, 20])));
        assert!(!record(&mut hook_first, ProgramState::Working, "b1"));
        assert_eq!(hook_first.summary(), one_shell);

        let mut record_first = WorkTracker::default();
        record_first.hook(&pre, || HashSet::from([10]));
        assert!(record(&mut record_first, ProgramState::Working, "b1"));
        assert!(record_first.hook(&post, || HashSet::from([10, 20])));
        assert_eq!(record_first.summary(), one_shell, "no agent and no title");

        for mut work in [hook_first, record_first] {
            assert!(record(&mut work, ProgramState::Clear, "b1"));
            assert!(work.summary().is_empty(), "cleared before its processes go");
            assert!(!work.follows_processes());
        }
    }

    #[test]
    fn an_agent_and_a_monitor_are_one_each() {
        let mut work = WorkTracker::default();
        record(&mut work, ProgramState::Working, "a1");
        work.hook(
            &call("PreToolUse", "Monitor", "t1", false, None),
            HashSet::new,
        );
        record(&mut work, ProgramState::Working, "b2");
        work.hook(
            &call("PostToolUse", "Monitor", "t1", false, Some("b2")),
            || HashSet::from([30]),
        );
        let summary = work.summary();
        assert_eq!(
            (summary.agents, summary.commands, summary.monitors),
            (1, 0, 1)
        );
        assert_eq!(
            summary.agent_title.as_deref(),
            Some("Background sleep task")
        );
        record(&mut work, ProgramState::Clear, "a1");
        assert_eq!(work.summary().agents, 0);
        assert_eq!(work.summary().monitors, 1);
    }

    #[test]
    fn a_command_whose_processes_ended_does_not_come_back() {
        let mut work = WorkTracker::default();
        work.hook(&call("PreToolUse", "Bash", "t1", true, None), HashSet::new);
        work.hook(&call("PostToolUse", "Bash", "t1", true, Some("b1")), || {
            HashSet::from([20])
        });
        assert!(work.prune(|_| false));
        assert!(
            !record(&mut work, ProgramState::Working, "b1"),
            "a late report"
        );
        assert!(work.summary().is_empty());
        assert!(!record(&mut work, ProgramState::Clear, "b1"));
    }

    #[test]
    fn a_command_moved_to_the_background_is_a_shell() {
        // It started in the foreground, so no processes were listed before it.
        let mut work = WorkTracker::default();
        let post = call("PostToolUse", "Bash", "t1", false, Some("b1"));
        assert!(!work.hook(&post, || panic!("no processes to compare with")));
        assert!(record(&mut work, ProgramState::Working, "b1"));
        assert_eq!((work.summary().agents, work.summary().commands), (0, 1));
        assert!(!work.prune(|_| false), "only its record ends it");
        assert!(record(&mut work, ProgramState::Clear, "b1"));
        assert!(work.summary().is_empty());
    }

    #[test]
    fn a_cleared_root_clears_tasks_followed_by_their_record() {
        let mut work = WorkTracker::default();
        work.hook(
            &call("PostToolUse", "Bash", "t1", false, Some("b1")),
            HashSet::new,
        );
        record(&mut work, ProgramState::Working, "b1");
        work.program_status(Agent::Claude, &report(ProgramState::Clear, None, None));
        assert!(work.summary().is_empty());
    }

    #[test]
    fn foreground_calls_and_other_tools_are_not_followed() {
        let mut work = WorkTracker::default();
        let mut asked = false;
        let plain = json!({"hook_event_name": "PreToolUse", "tool_name": "Bash", "tool_use_id": "t",
            "tool_input": {"command": "x"}});
        assert!(!work.hook(&plain, || {
            asked = true;
            HashSet::new()
        }));
        assert!(!asked, "no process listing for a foreground call");
        let monitor_pre =
            json!({"hook_event_name": "PreToolUse", "tool_name": "Monitor", "tool_use_id": "m"});
        let monitor_post =
            json!({"hook_event_name": "PostToolUse", "tool_name": "Monitor", "tool_use_id": "m"});
        work.hook(&monitor_pre, HashSet::new);
        assert!(work.hook(&monitor_post, || HashSet::from([30])));
        assert_eq!(work.summary().monitors, 1);
    }

    #[test]
    fn an_agy_review_lasts_until_the_next_report() {
        let mut work = WorkTracker::default();
        let review = ProgramStatus {
            state: ProgramState::Blocked,
            kind: Some(crate::event::NeedsReason::Permission),
            id: None,
            message: Some(Message("QXBwcm92ZSBwbGFu".into())), // "Approve plan"
            title: None,
        };
        assert!(work.program_status(Agent::Agy, &review));
        assert!(work.review());
        assert!(work.program_status(Agent::Agy, &report(ProgramState::Working, None, None)));
        assert!(!work.review(), "approved, or a new prompt");
        assert!(
            !WorkTracker::default().program_status(Agent::Claude, &review),
            "agy only"
        );
    }

    #[test]
    fn agy_status_line_work_reports_subagents_and_tasks() {
        let mut work = WorkTracker::default();
        assert!(work.set_agy_work(2, Some("Codebase Researcher".into()), 1));
        assert!(!work.set_agy_work(2, Some("Codebase Researcher".into()), 1));
        assert_eq!(
            work.summary(),
            BackgroundWork {
                agents: 2,
                commands: 1,
                monitors: 0,
                agent_title: Some("Codebase Researcher".into()),
            }
        );
        assert!(work.set_agy_work(0, Some("Stale".into()), 0));
        assert!(work.summary().is_empty());
        assert_eq!(work.summary().agent_title, None);
    }

    #[test]
    fn pending_background_calls_clear_on_turn_end_and_interrupt() {
        let mut work = WorkTracker::default();
        let pre = json!({"hook_event_name": "PreToolUse", "tool_name": "Bash", "tool_use_id": "t1",
            "tool_input": {"command": "x", "run_in_background": true}});
        let stop = json!({"hook_event_name": "Stop"});
        let interrupt = json!({"hook_event_name": "Interrupt"});
        let post = json!({"hook_event_name": "PostToolUse", "tool_name": "Bash", "tool_use_id": "t1",
            "tool_input": {"command": "x", "run_in_background": true}});

        work.hook(&pre, || HashSet::from([10]));
        work.hook(&stop, HashSet::new);
        assert!(
            !work.hook(&post, || HashSet::from([10, 20])),
            "orphaned PreToolUse must not linger after Stop"
        );

        work.hook(&pre, || HashSet::from([10]));
        work.hook(&interrupt, HashSet::new);
        assert!(
            !work.hook(&post, || HashSet::from([10, 21])),
            "orphaned PreToolUse must not linger after Interrupt"
        );
    }
}
