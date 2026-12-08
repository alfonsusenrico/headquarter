//! Session details for the app's header (`openspec/changes/add-session-header/design.md`,
//! D5): what each agent reports, kept in memory per session and sent only to clients
//! following that session. Nothing here is written to the index or the log.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use hq_protocol::{Frame, Response};
use hq_signals::details::{
    AgyStatusReport, CodexRollout, SessionDetails, codex_rollout, git_branch,
};
use hq_signals::event::Agent;
use hq_signals::now_ms;

use super::{Host, lock};
use crate::session::Outgoing;

/// How often followed sessions' branches and Codex rollouts are read again.
const DETAILS_INTERVAL: Duration = Duration::from_secs(2);

/// What the host knows about sessions' details.
#[derive(Default)]
pub(super) struct DetailsBook {
    /// What agents reported themselves (Claude's status line), by session id.
    reported: HashMap<String, SessionDetails>,
    /// Followed Codex rollouts with their bound conversation id, by session id.
    rollouts: HashMap<String, (String, CodexRollout)>,
    /// The details last sent for each session, so unchanged ones are not sent again.
    sent: HashMap<String, SessionDetails>,
}

impl Host {
    pub(super) fn details_loop(self: Arc<Self>) {
        loop {
            thread::sleep(DETAILS_INTERVAL);
            let followed = self.followed_sessions();
            self.prune_details(&followed);
            for session in followed {
                self.send_details(&session, false);
            }
        }
    }

    /// Evicts cached details and Codex rollout handles for sessions that are neither live
    /// nor followed by any client, so inactive sessions do not accumulate over uptime.
    fn prune_details(&self, followed: &[String]) {
        let live = lock(&self.live);
        let mut book = lock(&self.details);
        let keep = |id: &String| live.contains_key(id) || followed.contains(id);
        book.reported.retain(|id, _| keep(id));
        book.rollouts.retain(|id, _| keep(id));
        book.sent.retain(|id, _| keep(id));
    }

    /// Details an agent reported for a hosted session (Claude's status line); checked
    /// again here because they arrive over the hooks socket.
    pub(super) fn details_reported(&self, session: &str, raw: &str) {
        if !lock(&self.live).contains_key(session) {
            return;
        }
        let Ok(details) = serde_json::from_str::<SessionDetails>(raw) else {
            self.log.line("details payload unreadable");
            return;
        };
        // The status line names its conversation; another one's figures are not this
        // session's (fix-hook-session-match).
        if let Some(conversation) = serde_json::from_str::<serde_json::Value>(raw)
            .ok()
            .and_then(|value| value.get("session_id")?.as_str().map(str::to_owned))
        {
            let Some(hosted) = lock(&self.live).get(session).cloned() else {
                return;
            };
            if !self.own_report(&hosted, &conversation, None, now_ms()) {
                return;
            }
        }
        lock(&self.details)
            .reported
            .insert(session.to_owned(), details.sanitized());
        self.send_details(session, false);
    }

    /// Sanitized telemetry forwarded from an agy 1.5+ session's `--settings` `statusLine`.
    /// Re-validated here because it arrives over the hooks socket trust boundary.
    pub(super) fn agy_status_reported(&self, session: &str, raw: &str) {
        let Some(hosted) = lock(&self.live).get(session).cloned() else {
            return;
        };
        if hosted.agent != Agent::Agy {
            return;
        }
        let Ok(report) = serde_json::from_str::<AgyStatusReport>(raw) else {
            self.log.line("agy status payload unreadable");
            return;
        };
        let report = report.sanitized();

        lock(&self.details)
            .reported
            .insert(session.to_owned(), report.details);
        self.send_details(session, false);

        if let Some(conversation) = report.conversation_id {
            let (current, owned_by_other_live) = {
                let live_ids: HashSet<String> = lock(&self.live).keys().cloned().collect();
                let store = lock(&self.store);
                let current = store
                    .get(session)
                    .ok()
                    .flatten()
                    .and_then(|row| row.agent_session_id);
                let owned_by_other_live = store
                    .find_by_conversation(Agent::Agy, &conversation)
                    .ok()
                    .flatten()
                    .is_some_and(|other| other.id != session && live_ids.contains(&other.id));
                (current, owned_by_other_live)
            };
            if !owned_by_other_live {
                *lock(&hosted.conversation_known) = true;
                if current.as_deref() != Some(conversation.as_str()) {
                    self.record_conversation(Agent::Agy, session, &conversation);
                    self.log.line(&format!("conversation found id={session}"));
                }
            }
        }

        if hosted.set_agy_work(
            report.running_subagents,
            report.subagent_title,
            report.task_count,
        ) {
            self.broadcast(session);
        }

        if !report.quota_windows.is_empty() || report.plan_tier.is_some() {
            self.update_agy_usage_from_status_line(
                report.quota_windows,
                report.plan_tier,
                now_ms() / 1000,
            );
        }
    }

    /// A client now shows `session` (or nothing): it gets that session's details at
    /// once and whenever they change.
    pub(super) fn follow_details(&self, connection: u64, session: Option<String>) {
        let mut followed = Vec::new();
        for subscriber in lock(&self.subscribers).iter_mut() {
            if subscriber.connection == connection {
                subscriber.follows.clone_from(&session);
            }
            if let Some(id) = &subscriber.follows {
                followed.push(id.clone());
            }
        }
        self.prune_details(&followed);
        if let Some(session) = session {
            self.send_details(&session, true);
        }
    }

    /// The session ended: its details are dropped.
    pub(super) fn forget_details(&self, session: &str) {
        let mut book = lock(&self.details);
        book.reported.remove(session);
        book.rollouts.remove(session);
        book.sent.remove(session);
    }

    fn followed_sessions(&self) -> Vec<String> {
        let mut sessions: Vec<String> = lock(&self.subscribers)
            .iter()
            .filter_map(|subscriber| subscriber.follows.clone())
            .collect();
        sessions.sort();
        sessions.dedup();
        sessions
    }

    /// Gathers the session's details and sends them to its followers when they changed,
    /// or always with `force` (a client just started following).
    pub(super) fn send_details(&self, session: &str, force: bool) {
        let Ok(info) = self.info(session) else {
            return;
        };
        let conversation = info.agent_session_id.clone();
        let details = {
            let mut book = lock(&self.details);
            let mut details = match info.agent {
                Agent::Codex => codex_details(&mut book, session, conversation.as_deref()),
                Agent::Claude | Agent::Agy => {
                    book.reported.get(session).cloned().unwrap_or_default()
                }
            };
            if details.branch.is_none() {
                details.branch = git_branch(Path::new(&info.cwd));
            }
            if !force && book.sent.get(session) == Some(&details) {
                return;
            }
            book.sent.insert(session.to_owned(), details.clone());
            details
        };
        let frame = Frame::response(&Response::DetailsChanged {
            session: session.to_owned(),
            details,
        });
        lock(&self.subscribers).retain(|subscriber| {
            subscriber.follows.as_deref() != Some(session)
                || subscriber.tx.send(Outgoing::Frame(frame.clone())).is_ok()
        });
    }
}

/// A Codex session's details from its rollout file, once its conversation is known.
fn codex_details(
    book: &mut DetailsBook,
    session: &str,
    conversation: Option<&str>,
) -> SessionDetails {
    let home = hq_signals::paths::codex_home();
    codex_details_in(book, session, conversation, home.as_deref())
}

fn codex_details_in(
    book: &mut DetailsBook,
    session: &str,
    conversation: Option<&str>,
    codex_home: Option<&Path>,
) -> SessionDetails {
    let Some(conversation) = conversation else {
        book.rollouts.remove(session);
        return SessionDetails::default();
    };
    let stale = book
        .rollouts
        .get(session)
        .is_none_or(|(bound, _)| bound != conversation);
    if stale {
        book.rollouts.remove(session);
        let Some(path) = codex_home.and_then(|home| codex_rollout(home, conversation)) else {
            return SessionDetails::default();
        };
        book.rollouts.insert(
            session.to_owned(),
            (conversation.to_owned(), CodexRollout::new(path)),
        );
    }
    let (_, rollout) = book
        .rollouts
        .get_mut(session)
        .expect("inserted above when missing");
    rollout.poll();
    rollout.details().clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codex_details_rebinds_rollout_when_conversation_changes() {
        let dir = std::env::temp_dir().join(format!("hq-codex-rebind-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let day = dir.join("sessions").join("2026").join("12").join("04");
        std::fs::create_dir_all(&day).unwrap();
        let old = day.join("rollout-2026-12-04T01-00-00-conv-old.jsonl");
        let fresh = day.join("rollout-2026-12-04T01-05-00-conv-new.jsonl");
        std::fs::write(
            &old,
            "{\"type\":\"turn_context\",\"payload\":{\"model\":\"gpt-5.1-codex\"}}\n",
        )
        .unwrap();
        std::fs::write(
            &fresh,
            "{\"type\":\"turn_context\",\"payload\":{\"model\":\"gpt-5.3-codex\"}}\n",
        )
        .unwrap();

        let mut book = DetailsBook::default();
        let first = codex_details_in(&mut book, "s1", Some("conv-old"), Some(&dir));
        assert_eq!(first.model.as_deref(), Some("gpt-5.1-codex"));

        let second = codex_details_in(&mut book, "s1", Some("conv-new"), Some(&dir));
        assert_eq!(
            second.model.as_deref(),
            Some("gpt-5.3-codex"),
            "switching conversation after Codex /new must rebind rollout instead of reading old file"
        );

        std::fs::remove_dir_all(&dir).unwrap();
    }
}
