//! Who goes where, and how they get there (add-office-view D4, D5). The office steps 12
//! times a second while it moves, and not at all while it is still.

use std::collections::{HashMap, HashSet, VecDeque};

use super::cast::{Cast, Member, State};
use super::critters::Critter;
use super::pen::hash;
use super::plan::{Facing, Frame, Plan, RoomKind, Spot, TILE, Tile};
use super::route::route;

/// Art pixels a person walks in one step.
const STRIDE: f32 = 6.;
/// Steps between two poses of what moves in place: screens, robots, bubbles.
pub const STEPS_PER_TICK: u32 = 3;
/// How long an idle person stays somewhere, in steps: 14 to 36 seconds.
const STAY: (u32, u32) = (168, 264);

/// A small generator of repeatable numbers for choices that only need to look varied.
#[derive(Debug, Clone)]
pub struct Dice(u32);

impl Dice {
    pub fn new(seed: u32) -> Dice {
        Dice(seed | 1)
    }

    /// A number from 0 up to, not including, `sides`.
    pub fn roll(&mut self, sides: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0 as usize % sides.max(1)
    }
}

/// Where a person belongs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    AtDesk(usize),
    BesideDesk(usize),
    Queue(usize),
    Pastime(usize),
    Outside(usize),
    Home,
}

#[derive(Debug, Clone)]
pub struct Walker {
    pub id: String,
    pub x: f32,
    pub y: f32,
    pub place: Place,
    pub facing: Facing,
    /// Steps walked, for the legs.
    pub steps: u32,
    /// At home, behind a lit window.
    pub indoors: bool,
    tile: Tile,
    path: VecDeque<(f32, f32)>,
    stay_until: u32,
}

impl Walker {
    pub fn walking(&self) -> bool {
        !self.path.is_empty()
    }

    /// Goes on by `stride`, turning to where it is heading.
    fn walk(&mut self, stride: f32) {
        let mut left = stride;
        self.steps = self.steps.wrapping_add(1);
        while let Some(&(x, y)) = self.path.front() {
            let (dx, dy) = (x - self.x, y - self.y);
            let far = dx.hypot(dy);
            if far > 0.5 {
                self.facing = match (dx.abs() > dy.abs(), dx > 0., dy > 0.) {
                    (true, true, _) => Facing::Right,
                    (true, false, _) => Facing::Left,
                    (false, _, true) => Facing::Down,
                    (false, _, false) => Facing::Up,
                };
            }
            if far > left {
                self.x += dx / far * left;
                self.y += dy / far * left;
                return;
            }
            (self.x, self.y) = (x, y);
            left -= far;
            self.path.pop_front();
        }
    }
}

/// The feet of someone walking over a tile.
fn on_tile((x, y): Tile) -> (f32, f32) {
    ((x * TILE + 8) as f32, (y * TILE + 14) as f32)
}

pub struct World {
    pub cast: Cast,
    pub plan: Plan,
    pub walkers: Vec<Walker>,
    pub critters: Vec<Critter>,
    /// Steps taken since the office opened.
    pub step: u32,
    /// Each person's desk, as an index into the plan's.
    desks: HashMap<String, usize>,
    frame: Frame,
    zoom: i32,
    /// People do not walk: they are placed where they belong.
    pub still: bool,
    dice: Dice,
}

impl World {
    /// The office as it is now, with everyone already where they belong.
    pub fn new(cast: Cast, frame: Frame, still: bool, seed: u32) -> World {
        let plan = Plan::new(&cast, frame, 0);
        let mut world = World {
            critters: Vec::new(),
            walkers: Vec::new(),
            desks: HashMap::new(),
            step: 0,
            zoom: 0,
            dice: Dice::new(seed),
            cast,
            plan,
            frame,
            still,
        };
        world.settle_in(&HashSet::new());
        world
    }

    pub fn tick(&self) -> u32 {
        self.step / STEPS_PER_TICK
    }

    pub fn walker(&self, id: &str) -> Option<&Walker> {
        self.walkers.iter().find(|walker| walker.id == id)
    }

    pub fn spot(&self, place: Place) -> Spot {
        let plan = &self.plan;
        match place {
            Place::AtDesk(desk) => plan.desks[desk].seat,
            Place::BesideDesk(desk) => plan.desks[desk].beside,
            Place::Queue(position) => plan.queue[position],
            Place::Pastime(index) => plan.pastimes[index],
            Place::Outside(index) => plan.outside[index],
            Place::Home => plan.home,
        }
    }

    pub fn desk_owner(&self, desk: usize) -> Option<&Member> {
        self.cast
            .members
            .iter()
            .find(|member| self.desks.get(&member.id) == Some(&desk))
    }

    /// Who has arrived at each pastime.
    pub fn at_pastimes(&self) -> HashMap<usize, &Walker> {
        self.walkers
            .iter()
            .filter(|walker| !walker.walking())
            .filter_map(|walker| match walker.place {
                Place::Pastime(index) => Some((index, walker)),
                _ => None,
            })
            .collect()
    }

    /// Fits the office to a pane of another size or another zoom.
    pub fn fit(&mut self, frame: Frame, zoom: i32) {
        if self.frame == frame && self.zoom == zoom {
            return;
        }
        (self.frame, self.zoom) = (frame, zoom);
        self.rebuild(&HashSet::new());
    }

    pub fn zoom(&self) -> i32 {
        self.zoom
    }

    pub fn frame(&self) -> Frame {
        self.frame
    }

    /// Follows the sessions and groups. People walk to where they now belong.
    pub fn update(&mut self, cast: Cast) {
        if self.cast == cast {
            return;
        }
        let known: HashSet<&str> = self.cast.members.iter().map(|m| m.id.as_str()).collect();
        let mut arriving: HashSet<String> = cast
            .members
            .iter()
            .filter(|member| !known.contains(member.id.as_str()))
            .map(|member| member.id.clone())
            .collect();
        let same = self.cast.same_places(&cast);
        self.cast = cast;
        self.free_desks();
        let without = self.take_desks();
        if same && without.is_empty() {
            self.send_everyone(&HashSet::new(), false);
            return;
        }
        // The building changes: those who had no desk yet walk in, the others are there.
        arriving.extend(without);
        self.rebuild(&arriving);
    }

    /// Everyone is where they belong, as after a time out of sight.
    pub fn place_everyone(&mut self) {
        self.send_everyone(&HashSet::new(), true);
    }

    /// One step of everything that moves.
    pub fn advance(&mut self) {
        self.step = self.step.wrapping_add(1);
        let away: HashSet<&str> = self
            .cast
            .members
            .iter()
            .filter(|member| member.away)
            .map(|member| member.id.as_str())
            .collect();
        let mut restless = Vec::new();
        for (index, walker) in self.walkers.iter_mut().enumerate() {
            if away.contains(walker.id.as_str()) {
                continue;
            }
            if walker.walking() {
                walker.walk(STRIDE);
                if !walker.walking() && walker.place == Place::Home {
                    walker.indoors = true;
                }
            } else if matches!(walker.place, Place::Pastime(_)) && self.step >= walker.stay_until {
                restless.push(index);
            }
        }
        for index in restless {
            let place = self.choose_pastime(index);
            self.send(index, place, false);
        }
        for critter in &mut self.critters {
            critter.advance(&self.plan, self.step, &mut self.dice);
        }
    }

    fn rebuild(&mut self, arriving: &HashSet<String>) {
        self.plan = Plan::new(&self.cast, self.frame, self.zoom);
        self.settle_in(arriving);
    }

    /// Gives everyone a desk and a place in a new plan; only `arriving` people walk there.
    fn settle_in(&mut self, arriving: &HashSet<String>) {
        self.desks.clear();
        self.take_desks();
        self.critters = Critter::all(&self.plan, self.step, &mut self.dice);
        let cast = &self.cast;
        self.walkers
            .retain(|walker| cast.member(&walker.id).is_some());
        for member in &self.cast.members {
            if self.walkers.iter().any(|walker| walker.id == member.id) {
                continue;
            }
            let (x, y) = self.plan.home.at;
            self.walkers.push(Walker {
                id: member.id.clone(),
                x: x as f32,
                y: y as f32,
                place: Place::Home,
                facing: Facing::Down,
                steps: 0,
                indoors: true,
                tile: self.plan.home.tile,
                path: VecDeque::new(),
                stay_until: 0,
            });
        }
        // The plan may have fewer places than before.
        for walker in &mut self.walkers {
            let gone = match walker.place {
                Place::AtDesk(_) | Place::BesideDesk(_) => true,
                Place::Pastime(index) => index >= self.plan.pastimes.len(),
                Place::Outside(index) => index >= self.plan.outside.len(),
                Place::Queue(_) | Place::Home => false,
            };
            if gone || arriving.contains(&walker.id) {
                walker.place = Place::Home;
            }
            if arriving.contains(&walker.id) {
                let home = self.plan.home;
                (walker.x, walker.y) = (home.at.0 as f32, home.at.1 as f32);
                walker.tile = home.tile;
                walker.indoors = true;
                walker.path.clear();
            }
        }
        self.send_everyone(arriving, true);
    }

    fn free_desks(&mut self) {
        let cast = &self.cast;
        self.desks.retain(|id, _| {
            cast.member(id)
                .is_some_and(|member| member.state.has_desk())
        });
    }

    /// Gives a free desk to everyone in who has none, and tells who found none.
    fn take_desks(&mut self) -> Vec<String> {
        let mut without = Vec::new();
        for member in &self.cast.members {
            if !member.state.has_desk() || self.desks.contains_key(&member.id) {
                continue;
            }
            let free = self
                .plan
                .desks
                .iter()
                .enumerate()
                .position(|(index, desk)| {
                    let room = &self.plan.rooms[desk.room].kind;
                    matches!(room, RoomKind::Team { id, .. } if *id == member.room)
                        && !self.desks.values().any(|taken| *taken == index)
                });
            match free {
                Some(desk) => {
                    self.desks.insert(member.id.clone(), desk);
                }
                None => without.push(member.id.clone()),
            }
        }
        without
    }

    /// Sends everyone to where they belong. With `placed`, all but `arriving` are there at
    /// once.
    fn send_everyone(&mut self, arriving: &HashSet<String>, placed: bool) {
        let queue: HashMap<String, usize> = self
            .cast
            .queue()
            .into_iter()
            .enumerate()
            .map(|(position, member)| (member.id.clone(), position))
            .collect();
        let mut outside = 0;
        for member in self.cast.members.clone() {
            let Some(index) = self.walkers.iter().position(|w| w.id == member.id) else {
                continue;
            };
            let outside_place = outside;
            if member.state == State::Elsewhere {
                outside += 1;
            }
            // Out of reach, they stay as they were last seen.
            if member.away && !placed {
                continue;
            }
            let place = match (member.state, self.desks.get(&member.id).copied()) {
                (State::Elsewhere, _) if !self.plan.outside.is_empty() => {
                    Place::Outside(outside_place % self.plan.outside.len())
                }
                (State::Inactive | State::Elsewhere, _) | (_, None) => Place::Home,
                (State::Asking | State::Blocked, Some(desk)) => queue
                    .get(&member.id)
                    .filter(|position| **position < self.plan.queue.len())
                    .map_or(Place::BesideDesk(desk), |position| Place::Queue(*position)),
                (State::Unread, Some(desk)) => Place::BesideDesk(desk),
                (State::Idle, Some(desk)) if member.review => Place::BesideDesk(desk),
                (State::Idle, Some(_)) => match self.walkers[index].place {
                    here @ Place::Pastime(_) => here,
                    _ => self.choose_pastime(index),
                },
                (State::Working | State::Starting, Some(desk)) => Place::AtDesk(desk),
            };
            let at_once = placed && !arriving.contains(&member.id);
            self.send(index, place, at_once);
        }
    }

    /// A free pastime other than the present one, sooner beside someone who is alone at
    /// something for two. The desk when everything is taken.
    fn choose_pastime(&mut self, index: usize) -> Place {
        let taken: HashSet<usize> = self
            .walkers
            .iter()
            .filter_map(|walker| match walker.place {
                Place::Pastime(at) => Some(at),
                _ => None,
            })
            .collect();
        let mut choices = Vec::new();
        for (at, spot) in self.plan.pastimes.iter().enumerate() {
            if !taken.contains(&at) {
                let company = spot.mate.is_some_and(|mate| taken.contains(&mate));
                choices.extend(std::iter::repeat_n(at, if company { 5 } else { 1 }));
            }
        }
        self.walkers[index].stay_until =
            self.step + STAY.0 + self.dice.roll(STAY.1 as usize) as u32;
        if choices.is_empty() {
            let here = self.walkers[index].place;
            let desk = self.desks.get(&self.walkers[index].id);
            return match here {
                Place::Pastime(_) => here,
                _ => desk.map_or(Place::Home, |desk| Place::BesideDesk(*desk)),
            };
        }
        Place::Pastime(choices[self.dice.roll(choices.len())])
    }

    fn send(&mut self, index: usize, place: Place, at_once: bool) {
        let spot = self.spot(place);
        let at = (spot.at.0 as f32, spot.at.1 as f32);
        let walker = &self.walkers[index];
        if !at_once && walker.place == place {
            return;
        }
        // From the tile under a walker's feet, else from where they stand or sit.
        let from = if walker.walking() {
            let tile = |value: f32| (value / TILE as f32).floor() as i32;
            (tile(walker.x), tile(walker.y - 6.))
        } else {
            walker.tile
        };
        let way = (!at_once && !self.still)
            .then(|| route(&self.plan, from, spot.tile))
            .flatten();
        let walker = &mut self.walkers[index];
        (walker.place, walker.tile) = (place, spot.tile);
        match way {
            Some(way) => {
                walker.indoors = false;
                walker.path = way.into_iter().map(on_tile).collect();
                walker.path.push_back(at);
            }
            None => {
                walker.path.clear();
                (walker.x, walker.y) = at;
                walker.facing = spot.facing;
                walker.indoors = place == Place::Home;
            }
        }
    }
}

/// A number that differs from one opening of the office to the next.
pub fn seed(cast: &Cast, now_ms: u64) -> u32 {
    let first = cast.members.first().map_or("", |member| member.id.as_str());
    hash(first) ^ now_ms as u32
}

#[cfg(test)]
pub mod tests {
    use std::collections::HashMap;

    use hq_protocol::SessionInfo;
    use hq_signals::status::Status;

    use super::super::cast::tests::{elsewhere, group, session};
    use super::super::plan::tests::PANES;
    use super::*;

    pub fn cast_of(sessions: &[SessionInfo]) -> Cast {
        Cast::of(
            sessions,
            &[group(1, "Web"), group(2, "Ops")],
            &HashMap::new(),
        )
    }

    fn many(count: usize, status: Status) -> Vec<SessionInfo> {
        (0..count)
            .map(|index| {
                let mut session = session(&format!("s{index}"), status);
                session.created_at = index as u64;
                session.last_activity_at = index as u64;
                session.group = Some(1 + index as i64 % 2);
                session
            })
            .collect()
    }

    fn open(sessions: &[SessionInfo]) -> World {
        World::new(cast_of(sessions), PANES[0], false, 7)
    }

    fn place(world: &World, id: &str) -> Place {
        world.walker(id).expect("a person").place
    }

    /// Steps until nobody walks, for at most a minute of the office's time.
    fn arrive(world: &mut World) {
        for _ in 0..720 {
            if !world.walkers.iter().any(Walker::walking) {
                return;
            }
            world.advance();
        }
        panic!("someone never arrived");
    }

    fn at_place(world: &World, id: &str) -> bool {
        let walker = world.walker(id).expect("a person");
        let at = world.spot(walker.place).at;
        !walker.walking() && (walker.x, walker.y) == (at.0 as f32, at.1 as f32)
    }

    #[test]
    fn everyone_is_there_when_the_office_opens() {
        let mut sessions = many(8, Status::Working);
        sessions[1].status = Status::NeedsYou;
        sessions[2].status = Status::DoneUnread;
        sessions[3].status = Status::Done;
        (sessions[4].status, sessions[4].live) = (Status::Inactive, false);
        sessions[5].external = elsewhere();
        sessions[6].status = Status::Done;
        sessions[6].review = true;
        (sessions[7].status, sessions[7].live) = (Status::Inactive, false);
        sessions[7].starting = true;
        let world = open(&sessions);
        for walker in &world.walkers {
            assert!(at_place(&world, &walker.id), "{} walks", walker.id);
            assert_eq!(walker.indoors, walker.id == "s4");
        }
        assert!(matches!(place(&world, "s0"), Place::AtDesk(_)));
        assert_eq!(place(&world, "s1"), Place::Queue(0));
        assert!(matches!(place(&world, "s2"), Place::BesideDesk(_)));
        assert!(matches!(place(&world, "s3"), Place::Pastime(_)));
        assert_eq!(place(&world, "s4"), Place::Home);
        assert_eq!(place(&world, "s5"), Place::Outside(0));
        assert!(matches!(place(&world, "s6"), Place::BesideDesk(_)));
        assert!(matches!(place(&world, "s7"), Place::AtDesk(_)));
    }

    #[test]
    fn a_question_is_walked_to_the_owner_and_back() {
        let mut sessions = many(4, Status::Working);
        let mut world = open(&sessions);
        let desk = place(&world, "s2");
        sessions[2].status = Status::NeedsYou;
        world.update(cast_of(&sessions));
        assert!(world.walker("s2").expect("a person").walking());
        arrive(&mut world);
        assert_eq!(place(&world, "s2"), Place::Queue(0));
        sessions[2].status = Status::Working;
        world.update(cast_of(&sessions));
        arrive(&mut world);
        assert_eq!(place(&world, "s2"), desk, "back at the same desk");
        assert!(at_place(&world, "s2"));
    }

    #[test]
    fn the_queue_keeps_its_order_and_overflows_to_the_desks() {
        let mut sessions = many(9, Status::NeedsYou);
        let mut world = open(&sessions);
        for position in 0..6 {
            assert_eq!(
                place(&world, &format!("s{position}")),
                Place::Queue(position)
            );
        }
        for position in 6..9 {
            let id = format!("s{position}");
            assert!(matches!(place(&world, &id), Place::BesideDesk(_)), "{id}");
        }
        sessions[0].status = Status::Working;
        world.update(cast_of(&sessions));
        assert_eq!(place(&world, "s1"), Place::Queue(0));
        assert_eq!(
            place(&world, "s6"),
            Place::Queue(5),
            "the next one comes in"
        );
    }

    #[test]
    fn desks_are_freed_when_someone_goes_home_and_taken_again() {
        let mut sessions = many(4, Status::Working);
        (sessions[0].status, sessions[0].live) = (Status::Inactive, false);
        let mut world = open(&sessions);
        let desk = place(&world, "s2");
        (sessions[2].status, sessions[2].live) = (Status::Inactive, false);
        world.update(cast_of(&sessions));
        assert!(
            !world.walker("s2").expect("a person").indoors,
            "still walking"
        );
        arrive(&mut world);
        assert!(world.walker("s2").expect("a person").indoors);
        let Place::AtDesk(index) = desk else {
            panic!("s2 was at a desk");
        };
        assert!(world.desk_owner(index).is_none());

        // More people than desks: the room grows and the last one walks in.
        for index in [0, 2] {
            (sessions[index].status, sessions[index].live) = (Status::Working, true);
        }
        world.update(cast_of(&sessions));
        let mut desks: Vec<_> = sessions
            .iter()
            .map(|session| match place(&world, &session.id) {
                Place::AtDesk(desk) => desk,
                other => panic!("{} is at {other:?}", session.id),
            })
            .collect();
        desks.sort_unstable();
        desks.dedup();
        assert_eq!(desks.len(), 4);
        arrive(&mut world);
    }

    #[test]
    fn a_new_session_walks_in_and_a_removed_one_is_gone() {
        let mut sessions = many(3, Status::Working);
        let mut world = open(&sessions);
        let mut late = session("late", Status::Working);
        late.created_at = 99;
        late.group = Some(1);
        sessions.push(late);
        world.update(cast_of(&sessions));
        assert!(world.walker("late").expect("a person").walking());
        assert!(at_place(&world, "s0"), "the others stay where they are");
        arrive(&mut world);

        sessions.remove(0);
        world.update(cast_of(&sessions));
        assert!(world.walker("s0").is_none());
        assert_eq!(world.walkers.len(), 3);
        world.update(Cast::default());
        assert!(world.walkers.is_empty() && world.plan.desks.is_empty());
        world.advance();
    }

    #[test]
    fn idle_people_move_on_and_never_share_a_place() {
        let mut world = open(&many(12, Status::Done));
        let before: Vec<_> = world.walkers.iter().map(|w| w.place).collect();
        for _ in 0..3000 {
            world.advance();
            let mut taken = HashSet::new();
            for walker in &world.walkers {
                if let Place::Pastime(index) = walker.place {
                    assert!(taken.insert(index), "two people at {index}");
                }
            }
        }
        let after: Vec<_> = world.walkers.iter().map(|w| w.place).collect();
        assert_ne!(before, after);
    }

    #[test]
    fn people_out_of_reach_stay_still_until_their_computer_returns() {
        let sessions = many(3, Status::Done);
        let mut world = open(&sessions);
        let mut away = world.cast.clone();
        away.members[0].away = true;
        world.update(away.clone());
        let here = world.walker("s0").expect("a person").clone();
        for _ in 0..1500 {
            world.advance();
        }
        let now = world.walker("s0").expect("a person");
        assert_eq!((now.x, now.y, now.place), (here.x, here.y, here.place));
        away.members[0].away = false;
        away.members[0].state = State::Working;
        world.update(away);
        assert!(matches!(place(&world, "s0"), Place::AtDesk(_)));
    }

    #[test]
    fn nobody_walks_in_a_still_office() {
        let mut sessions = many(4, Status::Working);
        let mut world = World::new(cast_of(&sessions), PANES[0], true, 7);
        sessions[1].status = Status::Done;
        world.update(cast_of(&sessions));
        assert!(matches!(place(&world, "s1"), Place::Pastime(_)));
        assert!(at_place(&world, "s1"));
    }

    #[test]
    fn another_pane_size_keeps_everyone_where_they_belong() {
        let mut sessions = many(16, Status::Working);
        for session in &mut sessions[..5] {
            session.status = Status::Done;
        }
        let mut world = open(&sessions);
        for frame in PANES {
            world.fit(frame, 0);
            for walker in &world.walkers {
                assert!(at_place(&world, &walker.id), "{} in {frame:?}", walker.id);
            }
            for _ in 0..30 {
                world.advance();
            }
        }
    }

    #[test]
    fn the_same_seed_gives_the_same_office() {
        let run = || {
            let mut world = open(&many(10, Status::Done));
            (0..2000).for_each(|_| world.advance());
            let places: Vec<_> = world.walkers.iter().map(|w| (w.place, w.x, w.y)).collect();
            (places, world.critters)
        };
        assert_eq!(run(), run());
    }
}
