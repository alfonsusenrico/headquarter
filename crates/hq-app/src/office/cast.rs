//! Who is in the office: the sidebar's sessions as people and its groups as rooms
//! (add-office-view D3). States come from the sidebar's own functions, so the two cannot
//! disagree.

use std::collections::HashMap;

use hq_protocol::{GroupColor, GroupInfo, SessionInfo, sidebar};
use hq_signals::event::{Agent, NeedsReason};

use crate::sidebar::model::{Glyph, RowHost};

/// What a person is doing, as the sidebar's row says it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Working,
    /// Waiting for an answer, or for anything else from the owner.
    Asking,
    Blocked,
    Unread,
    Idle,
    Inactive,
    Starting,
    /// Running in another terminal; its status is not shown.
    Elsewhere,
}

impl State {
    fn of(session: &SessionInfo) -> State {
        match Glyph::of(session) {
            Glyph::Working => State::Working,
            Glyph::NeedsYou if session.needs_reason == Some(NeedsReason::Question) => State::Asking,
            Glyph::NeedsYou => State::Blocked,
            Glyph::IdleUnread => State::Unread,
            Glyph::Idle => State::Idle,
            Glyph::Inactive => State::Inactive,
            Glyph::Starting => State::Starting,
            Glyph::Elsewhere => State::Elsewhere,
        }
    }

    pub fn needs_owner(self) -> bool {
        matches!(self, State::Asking | State::Blocked)
    }

    /// Whether the person is in today, and so has a desk.
    pub fn has_desk(self) -> bool {
        !matches!(self, State::Inactive | State::Elsewhere)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    pub id: String,
    pub agent: Agent,
    pub name: String,
    /// The group's display id; `None` is "Ungrouped".
    pub room: Option<i64>,
    pub state: State,
    /// Why it needs the owner, for the card.
    pub reason: Option<NeedsReason>,
    /// Unix milliseconds.
    pub last_activity_at: u64,
    pub helpers: u16,
    /// Background commands or monitors.
    pub commands: u16,
    /// "2 agents, 1 shell", for the card.
    pub background: Option<String>,
    /// agy left a plan to review.
    pub review: bool,
    pub phone: Option<String>,
    /// The computer it runs on, when that is not this one.
    pub host: Option<String>,
    /// That computer cannot be reached now.
    pub away: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Room {
    pub id: Option<i64>,
    pub name: String,
    pub color: Option<GroupColor>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Cast {
    /// In the sidebar's order, "Ungrouped" last and only when someone is in it.
    pub rooms: Vec<Room>,
    /// Oldest session first, so desks do not change hands as people work.
    pub members: Vec<Member>,
}

impl Cast {
    pub fn of(
        sessions: &[SessionInfo],
        groups: &[GroupInfo],
        hosts: &HashMap<String, RowHost>,
    ) -> Cast {
        let mut rooms: Vec<Room> = groups
            .iter()
            .map(|group| Room {
                id: Some(group.id),
                name: group.name.clone(),
                color: Some(group.shown_color()),
            })
            .collect();
        let mut shown: Vec<&SessionInfo> = sessions.iter().filter(|s| s.in_sidebar).collect();
        shown.sort_by_key(|session| (session.created_at, session.id.as_str()));
        let members: Vec<Member> = shown
            .into_iter()
            .map(|session| {
                let host = hosts.get(&session.id);
                let state = State::of(session);
                let at_desk = state.has_desk();
                let work = &session.background;
                Member {
                    id: session.id.clone(),
                    agent: session.agent,
                    name: sidebar::display_title(session),
                    room: session
                        .group
                        .filter(|id| groups.iter().any(|group| group.id == *id)),
                    state,
                    reason: session.needs_reason,
                    last_activity_at: session.last_activity_at,
                    helpers: if at_desk { work.agents } else { 0 },
                    commands: if at_desk {
                        work.commands.saturating_add(work.monitors)
                    } else {
                        0
                    },
                    background: at_desk
                        .then(|| sidebar::background_counts(work))
                        .flatten()
                        .map(|counts| format!("{counts} in the background")),
                    review: at_desk && sidebar::beside(session) == Some(sidebar::Beside::Review),
                    phone: session.phone.clone(),
                    host: host.and_then(|host| host.label.clone()),
                    away: host.is_some_and(|host| host.away),
                }
            })
            .collect();
        if members.iter().any(|member| member.room.is_none()) {
            rooms.push(Room {
                id: None,
                name: "Ungrouped".to_owned(),
                color: None,
            });
        }
        Cast { rooms, members }
    }

    pub fn member(&self, id: &str) -> Option<&Member> {
        self.members.iter().find(|member| member.id == id)
    }

    /// Those waiting for the owner, the longest wait first, as in "Needs you".
    pub fn queue(&self) -> Vec<&Member> {
        let mut queue: Vec<&Member> = self
            .members
            .iter()
            .filter(|member| member.state.needs_owner())
            .collect();
        queue.sort_by_key(|member| (member.last_activity_at, member.id.as_str()));
        queue
    }

    /// Whether the same people sit in the same rooms, so the building can stay as it is.
    pub fn same_places(&self, other: &Cast) -> bool {
        self.rooms == other.rooms
            && self.members.len() == other.members.len()
            && self
                .members
                .iter()
                .zip(&other.members)
                .all(|(one, two)| one.id == two.id && one.room == two.room)
    }
}

#[cfg(test)]
pub mod tests {
    use hq_protocol::{External, Origin};
    use hq_signals::status::Status;

    use super::*;

    /// Running in a terminal outside Headquarter.
    pub fn elsewhere() -> Option<External> {
        Some(External {
            pid: None,
            status: None,
            background: false,
        })
    }

    pub fn session(id: &str, status: Status) -> SessionInfo {
        SessionInfo {
            id: id.to_owned(),
            agent: Agent::Claude,
            cwd: "/work".to_owned(),
            name: id.to_owned(),
            agent_session_id: None,
            status,
            needs_reason: None,
            created_at: 0,
            last_activity_at: 0,
            ended_at: None,
            live: status != Status::Inactive,
            origin: Origin::Hosted,
            title: None,
            external: None,
            in_sidebar: true,
            group: None,
            owner_named: false,
            starting: false,
            start_error: None,
            offered: true,
            phone: None,
            background: hq_signals::work::BackgroundWork::default(),
            review: false,
            folder_exists: true,
        }
    }

    pub fn group(id: i64, name: &str) -> GroupInfo {
        GroupInfo {
            id,
            name: name.to_owned(),
            collapsed: false,
            color: None,
        }
    }

    fn state(session: SessionInfo) -> State {
        Cast::of(&[session], &[], &HashMap::new()).members[0].state
    }

    #[test]
    fn every_state_follows_the_sidebar() {
        let with = |status, change: fn(&mut SessionInfo)| {
            let mut session = session("a", status);
            change(&mut session);
            state(session)
        };
        let plain = |status| with(status, |_| {});
        assert_eq!(plain(Status::Working), State::Working);
        assert_eq!(plain(Status::DoneUnread), State::Unread);
        assert_eq!(plain(Status::Done), State::Idle);
        assert_eq!(plain(Status::Inactive), State::Inactive);
        assert_eq!(plain(Status::NeedsYou), State::Blocked);
        for reason in [
            NeedsReason::Permission,
            NeedsReason::Auth,
            NeedsReason::Input,
            NeedsReason::Unknown,
        ] {
            let mut asking = session("a", Status::NeedsYou);
            asking.needs_reason = Some(reason);
            assert_eq!(state(asking), State::Blocked, "{reason:?}");
        }
        let question = |s: &mut SessionInfo| s.needs_reason = Some(NeedsReason::Question);
        assert_eq!(with(Status::NeedsYou, question), State::Asking);
        assert_eq!(
            with(Status::Inactive, |s| s.starting = true),
            State::Starting
        );
    }

    #[test]
    fn a_session_in_another_terminal_tells_no_status() {
        for status in [Status::Working, Status::NeedsYou, Status::Inactive] {
            let mut outside = session("a", status);
            outside.external = elsewhere();
            outside.background.agents = 2;
            let cast = Cast::of(&[outside], &[], &HashMap::new());
            assert_eq!(cast.members[0].state, State::Elsewhere);
            assert_eq!(cast.members[0].helpers, 0);
            assert!(cast.queue().is_empty());
        }
    }

    #[test]
    fn rooms_follow_the_sidebars_groups() {
        let mut folded = group(2, "ops");
        folded.collapsed = true;
        let groups = [group(1, "Web"), folded];
        let mut here = session("here", Status::Working);
        here.group = Some(2);
        let mut there = session("there", Status::Done);
        there.group = Some(2);
        let mut hidden = session("hidden", Status::Done);
        hidden.in_sidebar = false;
        let hosts = HashMap::from([(
            "there".to_owned(),
            RowHost {
                label: Some("server".to_owned()),
                home: None,
                away: true,
            },
        )]);

        let cast = Cast::of(&[here.clone(), there, hidden.clone()], &groups, &hosts);
        let names: Vec<_> = cast.rooms.iter().map(|room| room.name.as_str()).collect();
        assert_eq!(
            names,
            ["Web", "ops"],
            "no Ungrouped room without its people"
        );
        assert_eq!(cast.members.len(), 2);
        assert!(cast.members.iter().all(|member| member.room == Some(2)));
        let away = cast.member("there").expect("listed");
        assert_eq!((away.host.as_deref(), away.away), (Some("server"), true));

        // A group that is gone leaves its people ungrouped, as in the sidebar.
        let cast = Cast::of(&[here], &[group(1, "Web")], &HashMap::new());
        assert_eq!(cast.rooms.last().map(|room| room.id), Some(None));
        assert_eq!(cast.members[0].room, None);
    }

    #[test]
    fn background_work_and_a_plan_show_at_the_desk() {
        let mut busy = session("a", Status::Done);
        busy.background.agents = 2;
        busy.background.monitors = 1;
        let mut planned = session("b", Status::Done);
        planned.review = true;
        let cast = Cast::of(&[busy, planned], &[], &HashMap::new());
        assert_eq!((cast.members[0].helpers, cast.members[0].commands), (2, 1));
        assert!(!cast.members[0].review && cast.members[1].review);
    }

    #[test]
    fn the_longest_wait_is_first_in_the_queue() {
        let mut late = session("late", Status::NeedsYou);
        late.last_activity_at = 9;
        let mut early = session("early", Status::NeedsYou);
        early.last_activity_at = 3;
        early.created_at = 7;
        let cast = Cast::of(&[late, early], &[], &HashMap::new());
        let queue: Vec<_> = cast.queue().iter().map(|m| m.id.as_str()).collect();
        assert_eq!(queue, ["early", "late"]);
    }
}
