//! The five-state session status machine.
//!
//! The tracker keeps independent flags and derives the status with a fixed
//! precedence (needs-you > working > done-unread > done), so conflicting signals
//! resolve the same way regardless of arrival order. Work the agent runs in the
//! background is shown beside the status, not as working (`work`, add-background-work-status
//! D4). A session whose agent is not running is inactive
//! whatever its flags say; a running one never becomes inactive by waiting.

use serde::{Deserialize, Serialize};

use crate::event::{EventKind, NeedsReason};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Status {
    Working,
    NeedsYou,
    DoneUnread,
    Done,
    Inactive,
}

impl Status {
    /// The words the owner sees; the serialized names stay as they were stored.
    pub fn label(self) -> &'static str {
        match self {
            Status::Working => "working",
            Status::NeedsYou => "needs you",
            Status::DoneUnread => "idle, not read yet",
            Status::Done => "idle",
            // The agent is not running; the owner resumes it (add-inactive-sessions).
            Status::Inactive => "inactive",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Thresholds {
    /// For agents without structured events: output quiet for this long ends a turn.
    pub quiet_after_ms: u64,
    /// Output this soon after a keystroke is treated as the keystroke's echo.
    pub echo_window_ms: u64,
}

impl Default for Thresholds {
    fn default() -> Self {
        Thresholds {
            quiet_after_ms: 5_000,
            echo_window_ms: 300,
        }
    }
}

#[derive(Debug, Clone)]
pub struct SessionTracker {
    thresholds: Thresholds,
    /// Whether the agent reports turns through structured events. When it does not,
    /// output activity and quiet periods stand in for them.
    structured: bool,
    alive: bool,
    working: bool,
    needs: Option<NeedsReason>,
    /// A question asked beside the chat's own status, which its reports leave open.
    startup_question: Option<NeedsReason>,
    unread: bool,
    /// Whether the owner has prompted or typed since launch. Agents report their own
    /// startup as a turn; nothing is unread until the owner has asked for something.
    engaged: bool,
    /// A hook ended the turn and none has started another. Claude Code goes on reporting
    /// `working` while work it left in the background runs (show-background-while-working D1).
    turn_over: bool,
    /// The agent has reported `working` since its turn ended.
    waits: bool,
    last_output_ms: u64,
    last_input_ms: Option<u64>,
}

impl SessionTracker {
    pub fn new(structured: bool, thresholds: Thresholds, now_ms: u64) -> Self {
        SessionTracker {
            thresholds,
            structured,
            alive: true,
            working: false,
            needs: None,
            startup_question: None,
            unread: false,
            engaged: false,
            turn_over: false,
            waits: false,
            last_output_ms: now_ms,
            last_input_ms: None,
        }
    }

    pub fn needs_reason(&self) -> Option<NeedsReason> {
        self.startup_question.or(self.needs)
    }

    /// Whether the owner has prompted or typed since the agent started.
    pub fn engaged(&self) -> bool {
        self.engaged
    }

    /// An agent's own report (OSC 7501) that it is working. After a hook has ended the turn
    /// it is only waiting while `background` work is left, not working on a turn.
    pub fn reported_working(&mut self, background: bool, now_ms: u64) {
        self.waits = self.turn_over;
        if self.turn_over && background {
            self.structured = true;
            self.working = false;
            self.needs = None;
        } else {
            self.apply(EventKind::ToolActivity, now_ms);
        }
    }

    /// A hook ended the turn: until the next one starts, the agent's `working` reports are
    /// about the work it left in the background.
    pub fn turn_ended(&mut self) {
        self.turn_over = true;
        self.waits = false;
    }

    /// The conversation goes on: a prompt, or a tool call of its own.
    pub fn turn_resumed(&mut self, now_ms: u64) {
        let waited = std::mem::take(&mut self.waits);
        self.turn_over = false;
        if waited {
            self.apply(EventKind::ToolActivity, now_ms);
        }
    }

    /// The last of the background work ended. An agent that still says it is working is
    /// about to take the result up.
    pub fn background_ended(&mut self, now_ms: u64) {
        if self.waits && self.needs.is_none() {
            self.apply(EventKind::ToolActivity, now_ms);
        }
    }

    pub fn apply(&mut self, event: EventKind, now_ms: u64) {
        // An agent that reports its turns (hooks or OSC 7501) is trusted over the
        // output-activity heuristic from then on.
        if matches!(
            event,
            EventKind::PromptSubmitted
                | EventKind::ToolActivity
                | EventKind::NeedsInput(_)
                | EventKind::StartupQuestion(_)
                | EventKind::TurnComplete
                | EventKind::TurnFailed
                | EventKind::Interrupted
        ) {
            self.structured = true;
        }
        match event {
            EventKind::Started | EventKind::PromptSubmitted => {
                self.turn_over = false;
                self.waits = false;
            }
            EventKind::NeedsInput(_)
            | EventKind::TurnComplete
            | EventKind::TurnFailed
            | EventKind::Interrupted
            | EventKind::Ended => self.waits = false,
            _ => {}
        }
        match event {
            EventKind::Started => {
                self.alive = true;
                self.working = false;
                self.needs = None;
                self.startup_question = None;
                self.unread = false;
            }
            EventKind::PromptSubmitted | EventKind::ToolActivity => {
                if event == EventKind::PromptSubmitted {
                    self.engaged = true;
                }
                self.working = true;
                self.needs = None;
                self.unread = false;
            }
            // A report without a reason must not hide one already known (Codex sends
            // the reason in a notification and a reasonless OSC 7501 report).
            EventKind::NeedsInput(NeedsReason::Unknown) if self.needs.is_some() => {}
            EventKind::NeedsInput(reason) => self.needs = Some(reason),
            EventKind::StartupQuestion(reason) => self.startup_question = Some(reason),
            EventKind::StartupQuestionClosed => self.startup_question = None,
            EventKind::TurnComplete | EventKind::TurnFailed => {
                // Only a turn that was running leaves something unread; agents also
                // report completion when idle at startup or twice per turn.
                if self.engaged && (self.working || self.needs.is_some()) {
                    self.unread = true;
                }
                self.working = false;
                self.needs = None;
            }
            EventKind::Interrupted => {
                self.working = false;
                self.needs = None;
            }
            EventKind::Ended => {
                self.alive = false;
                self.working = false;
                self.needs = None;
                self.startup_question = None;
            }
            EventKind::OutputActivity => {
                if self.structured {
                    return;
                }
                let is_echo = self.last_input_ms.is_some_and(|input| {
                    now_ms.saturating_sub(input) <= self.thresholds.echo_window_ms
                });
                if !is_echo && self.engaged {
                    self.working = true;
                    self.unread = false;
                    self.last_output_ms = now_ms;
                }
            }
            EventKind::Compacted => {}
            EventKind::Seen => {
                self.engaged = true;
                self.last_input_ms = Some(now_ms);
                if !self.working && self.needs.is_none() {
                    self.unread = false;
                }
            }
        }
    }

    /// The owner looked at the session without typing: what finished is now read,
    /// but looking is not asking for work, so it does not engage the session.
    pub fn viewed(&mut self) {
        if !self.working && self.needs.is_none() {
            self.unread = false;
        }
    }

    /// Advances time-based transitions; call periodically.
    pub fn tick(&mut self, now_ms: u64) {
        if !self.structured
            && self.working
            && now_ms.saturating_sub(self.last_output_ms) >= self.thresholds.quiet_after_ms
        {
            self.working = false;
            self.unread = self.engaged;
        }
    }

    pub fn status(&self) -> Status {
        if !self.alive {
            Status::Inactive
        } else if self.needs_reason().is_some() {
            Status::NeedsYou
        } else if self.working {
            Status::Working
        } else if self.unread {
            Status::DoneUnread
        } else {
            Status::Done
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A started session the owner has already typed into.
    fn tracker(structured: bool) -> SessionTracker {
        let mut tracker = SessionTracker::new(structured, Thresholds::default(), 0);
        tracker.apply(EventKind::Started, 0);
        tracker.apply(EventKind::Seen, 0);
        tracker
    }

    #[test]
    fn fresh_session_is_done() {
        assert_eq!(tracker(true).status(), Status::Done);
    }

    /// A Claude Code turn that ended with a hook while a command it started still runs, and
    /// was reported working right after (timeline in evidence/working-hints).
    fn waiting() -> SessionTracker {
        let mut t = tracker(true);
        t.apply(EventKind::PromptSubmitted, 10);
        t.reported_working(true, 11);
        assert_eq!(t.status(), Status::Working, "the turn itself");
        t.apply(EventKind::TurnComplete, 20);
        t.turn_ended();
        t.reported_working(true, 21);
        assert_eq!(t.status(), Status::DoneUnread);
        t
    }

    #[test]
    fn a_compaction_changes_no_status() {
        let mut t = tracker(true);
        t.apply(EventKind::Compacted, 5);
        assert_eq!(t.status(), Status::Done);

        t.apply(EventKind::PromptSubmitted, 10);
        t.apply(EventKind::Compacted, 20);
        assert_eq!(t.status(), Status::Working);
        t.apply(EventKind::TurnComplete, 30);
        t.apply(EventKind::Compacted, 40);
        assert_eq!(t.status(), Status::DoneUnread, "the reply is still unread");

        // `/compact` while a command an earlier turn left still runs.
        let mut t = waiting();
        t.reported_working(true, 50);
        t.apply(EventKind::Compacted, 60);
        t.reported_working(true, 61);
        assert_eq!(t.status(), Status::DoneUnread, "still only waiting");
    }

    #[test]
    fn an_ended_turn_stays_ended_while_background_work_is_left() {
        let mut t = waiting();
        t.reported_working(true, 30);
        assert_eq!(t.status(), Status::DoneUnread, "reported again");
        t.viewed();
        t.reported_working(true, 40);
        assert_eq!(t.status(), Status::Done, "read, and still waiting");
    }

    #[test]
    fn a_prompt_or_a_tool_call_starts_the_turn_again() {
        let mut prompted = waiting();
        prompted.apply(EventKind::PromptSubmitted, 30);
        assert_eq!(prompted.status(), Status::Working);
        prompted.reported_working(true, 31);
        assert_eq!(prompted.status(), Status::Working, "a turn beside the work");

        let mut called = waiting();
        called.turn_resumed(30);
        assert_eq!(called.status(), Status::Working);
        called.reported_working(true, 31);
        assert_eq!(called.status(), Status::Working);
    }

    #[test]
    fn the_work_ending_wakes_an_agent_that_says_it_works() {
        let mut t = waiting();
        t.background_ended(30);
        assert_eq!(t.status(), Status::Working);
        t.apply(EventKind::TurnComplete, 40);
        assert_eq!(t.status(), Status::DoneUnread, "the reply about it");

        let mut done = waiting();
        done.apply(EventKind::TurnComplete, 30); // OSC 7501 `done`
        done.background_ended(40);
        assert_eq!(done.status(), Status::DoneUnread, "it no longer says so");
    }

    #[test]
    fn background_work_asking_needs_you_then_waits_again() {
        let mut t = waiting();
        t.apply(EventKind::NeedsInput(NeedsReason::Permission), 30);
        assert_eq!(t.status(), Status::NeedsYou);
        t.background_ended(31);
        assert_eq!(t.status(), Status::NeedsYou, "the question stays");
        t.reported_working(true, 40);
        assert_eq!(t.status(), Status::DoneUnread, "answered");
    }

    #[test]
    fn without_the_hook_or_background_work_reports_are_followed() {
        let mut no_hook = tracker(true);
        no_hook.apply(EventKind::PromptSubmitted, 10);
        no_hook.apply(EventKind::TurnComplete, 20);
        no_hook.reported_working(true, 21);
        assert_eq!(no_hook.status(), Status::Working);

        let mut nothing_left = tracker(true);
        nothing_left.apply(EventKind::PromptSubmitted, 10);
        nothing_left.apply(EventKind::TurnComplete, 20);
        nothing_left.turn_ended();
        nothing_left.reported_working(false, 21);
        assert_eq!(nothing_left.status(), Status::Working);
    }

    #[test]
    fn a_late_tool_call_does_not_restart_a_finished_turn() {
        let mut t = tracker(true);
        t.apply(EventKind::PromptSubmitted, 10);
        t.apply(EventKind::TurnComplete, 20);
        t.turn_ended();
        t.turn_resumed(21);
        assert_eq!(t.status(), Status::DoneUnread);
    }

    #[test]
    fn permission_request_while_working_needs_you() {
        let mut t = tracker(true);
        t.apply(EventKind::PromptSubmitted, 10);
        t.apply(EventKind::NeedsInput(NeedsReason::Permission), 20);
        assert_eq!(t.status(), Status::NeedsYou);
        assert_eq!(t.needs_reason(), Some(NeedsReason::Permission));
    }

    #[test]
    fn tool_activity_after_needs_you_is_working() {
        let mut t = tracker(true);
        t.apply(EventKind::PromptSubmitted, 10);
        t.apply(EventKind::NeedsInput(NeedsReason::Permission), 20);
        t.apply(EventKind::ToolActivity, 30);
        assert_eq!(t.status(), Status::Working);
    }

    #[test]
    fn new_prompt_after_needs_you_is_working() {
        let mut t = tracker(true);
        t.apply(EventKind::NeedsInput(NeedsReason::Question), 20);
        t.apply(EventKind::PromptSubmitted, 30);
        assert_eq!(t.status(), Status::Working);
    }

    #[test]
    fn needs_you_outranks_working_in_either_order() {
        let mut t = tracker(true);
        t.apply(EventKind::NeedsInput(NeedsReason::Permission), 10);
        t.apply(EventKind::OutputActivity, 11);
        assert_eq!(t.status(), Status::NeedsYou);
    }

    #[test]
    fn turn_complete_is_unread_until_seen() {
        let mut t = tracker(true);
        t.apply(EventKind::PromptSubmitted, 10);
        t.apply(EventKind::TurnComplete, 20);
        assert_eq!(t.status(), Status::DoneUnread);
        t.apply(EventKind::Seen, 30);
        assert_eq!(t.status(), Status::Done);
    }

    #[test]
    fn failed_turn_is_unread() {
        let mut t = tracker(true);
        t.apply(EventKind::PromptSubmitted, 10);
        t.apply(EventKind::TurnFailed, 20);
        assert_eq!(t.status(), Status::DoneUnread);
    }

    #[test]
    fn seen_while_needing_you_keeps_needs_you() {
        let mut t = tracker(true);
        t.apply(EventKind::NeedsInput(NeedsReason::Permission), 10);
        t.apply(EventKind::Seen, 20);
        assert_eq!(t.status(), Status::NeedsYou);
    }

    #[test]
    fn startup_turn_before_the_owner_engages_is_not_unread() {
        let mut t = SessionTracker::new(true, Thresholds::default(), 0);
        t.apply(EventKind::ToolActivity, 10);
        assert_eq!(t.status(), Status::Working);
        t.apply(EventKind::TurnComplete, 20);
        assert_eq!(t.status(), Status::Done);
    }

    #[test]
    fn unstructured_startup_output_is_not_work() {
        let mut t = SessionTracker::new(false, Thresholds::default(), 0);
        t.apply(EventKind::OutputActivity, 1_000);
        t.tick(10_000);
        assert_eq!(t.status(), Status::Done);
    }

    #[test]
    fn completion_without_a_running_turn_is_not_unread() {
        let mut t = tracker(true);
        t.apply(EventKind::TurnComplete, 10);
        assert_eq!(t.status(), Status::Done);
    }

    #[test]
    fn a_startup_question_lasts_until_it_is_closed() {
        let mut t = SessionTracker::new(true, Thresholds::default(), 0);
        t.apply(EventKind::StartupQuestion(NeedsReason::Permission), 10);
        assert_eq!(t.status(), Status::NeedsYou);
        assert_eq!(t.needs_reason(), Some(NeedsReason::Permission));
        // The chat reports its own status beside the question.
        t.apply(EventKind::Interrupted, 20);
        assert_eq!(t.status(), Status::NeedsYou);
        t.apply(EventKind::StartupQuestionClosed, 30);
        assert_eq!(t.status(), Status::Done, "nothing is left unread");

        t.apply(EventKind::ToolActivity, 40);
        t.apply(EventKind::StartupQuestion(NeedsReason::Question), 50);
        t.apply(EventKind::StartupQuestionClosed, 60);
        assert_eq!(t.status(), Status::Working, "the chat's status returns");

        t.apply(EventKind::StartupQuestion(NeedsReason::Permission), 70);
        t.apply(EventKind::Ended, 80);
        assert_eq!(t.needs_reason(), None);
        assert_eq!(t.status(), Status::Inactive);
    }

    #[test]
    fn unknown_reason_keeps_a_known_one() {
        let mut t = tracker(true);
        t.apply(EventKind::NeedsInput(NeedsReason::Permission), 10);
        t.apply(EventKind::NeedsInput(NeedsReason::Unknown), 11);
        assert_eq!(t.needs_reason(), Some(NeedsReason::Permission));
        t.apply(EventKind::ToolActivity, 12);
        t.apply(EventKind::NeedsInput(NeedsReason::Unknown), 13);
        assert_eq!(t.needs_reason(), Some(NeedsReason::Unknown));
    }

    #[test]
    fn viewing_reads_without_engaging() {
        let mut t = SessionTracker::new(true, Thresholds::default(), 0);
        t.viewed();
        t.apply(EventKind::ToolActivity, 10);
        t.apply(EventKind::TurnComplete, 20);
        assert_eq!(t.status(), Status::Done, "startup turn is not unread");

        let mut t = tracker(true);
        t.apply(EventKind::PromptSubmitted, 10);
        t.apply(EventKind::TurnComplete, 20);
        t.viewed();
        assert_eq!(t.status(), Status::Done);
    }

    #[test]
    fn interrupt_returns_to_done_without_unread() {
        let mut t = tracker(true);
        t.apply(EventKind::PromptSubmitted, 10);
        t.apply(EventKind::Interrupted, 20);
        assert_eq!(t.status(), Status::Done);
    }

    #[test]
    fn agent_exit_is_inactive() {
        let mut t = tracker(true);
        t.apply(EventKind::PromptSubmitted, 10);
        t.apply(EventKind::Ended, 20);
        assert_eq!(t.status(), Status::Inactive);
    }

    #[test]
    fn a_running_session_stays_done_however_long_it_waits() {
        let mut t = tracker(true);
        t.tick(12 * 60 * 60 * 1000);
        assert_eq!(t.status(), Status::Done);
    }

    #[test]
    fn structured_agents_ignore_output_activity() {
        let mut t = tracker(true);
        t.apply(EventKind::OutputActivity, 1_000);
        assert_eq!(t.status(), Status::Done);
    }

    #[test]
    fn unstructured_output_then_quiet_completes_turn() {
        let mut t = tracker(false);
        t.apply(EventKind::OutputActivity, 1_000);
        t.tick(2_000);
        assert_eq!(t.status(), Status::Working);
        t.tick(6_000);
        assert_eq!(t.status(), Status::DoneUnread);
    }

    #[test]
    fn structured_signal_overrides_the_quiet_rule() {
        let mut t = tracker(false);
        t.apply(EventKind::OutputActivity, 1_000);
        t.apply(EventKind::ToolActivity, 1_100);
        t.tick(60_000);
        assert_eq!(t.status(), Status::Working);
        t.apply(EventKind::OutputActivity, 61_000);
        t.apply(EventKind::TurnComplete, 62_000);
        t.tick(120_000);
        assert_eq!(t.status(), Status::DoneUnread);
    }

    #[test]
    fn unstructured_keystroke_echo_is_not_work() {
        let mut t = tracker(false);
        t.apply(EventKind::Seen, 1_000);
        t.apply(EventKind::OutputActivity, 1_100);
        assert_eq!(t.status(), Status::Done);
        t.apply(EventKind::OutputActivity, 1_500);
        assert_eq!(t.status(), Status::Working);
    }
}
