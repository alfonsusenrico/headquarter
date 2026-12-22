//! The picture of the office at one moment: what stands where and what hides what, the
//! names over it, and who is under the pointer (add-office-view D4, D8).

use hq_signals::event::Agent;

use super::art::{self, Resident, Sign};
use super::cast::{Member, State};
use super::critters::Critter;
use super::palette::{Palette, RED};
use super::pen::{Item, Pen, Rect, hash, rgb, rgba};
use super::people::{Dress, WIDTH, Wardrobe};
use super::plan::{Facing, Pastime, Pose, Prop, RoomKind, TILE};
use super::seating::{Place, Walker, World};

/// The owner's look, whoever they are.
const OWNER: &str = "owner";
/// Background agents drawn at a desk at most.
const ROBOTS: u16 = 3;

/// Everything over the floor, in the order it is drawn.
pub fn items(
    world: &World,
    p: &Palette,
    wardrobe: &mut Wardrobe,
    chosen: Option<&str>,
) -> Vec<Item> {
    let mut items: Vec<Item> = Vec::new();
    let mut add = |depth: i32, draw: &mut dyn FnMut(&mut Vec<Rect>)| {
        let mut rects = Vec::new();
        draw(&mut rects);
        if !rects.is_empty() {
            items.push(Item { depth, rects });
        }
    };
    let plan = &world.plan;
    let tick = world.tick();
    let here = world.at_pastimes();

    for (depth, prop) in &plan.props {
        add(*depth, &mut |rects| match *prop {
            Prop::OwnerDesk { x, y } => {
                let owner = wardrobe.person(OWNER, Dress::Owner);
                art::owner_desk(&mut Pen::at(rects, x, y), p, owner);
            }
            Prop::Sofa { x, y } => art::sofa(&mut Pen::at(rects, x, y), p),
            Prop::CoffeeTable { x, y } => art::coffee_table(&mut Pen::at(rects, x, y), p),
            Prop::CoffeeBar { x, y } => art::coffee_bar(&mut Pen::at(rects, x, y), p, tick),
            Prop::Pond { x, y } => art::pond(&mut Pen::at(rects, x, y), p, tick),
            Prop::Bench { x, y } => art::bench(&mut Pen::at(rects, x, y), p),
            Prop::Arcade { x, y, second } => {
                art::arcade(&mut Pen::at(rects, x, y), p, second, tick);
            }
            Prop::TennisTable {
                x,
                y,
                players: (one, two),
            } => {
                let playing = here.contains_key(&one) && here.contains_key(&two);
                let ball = playing.then_some(world.step);
                art::tennis_table(&mut Pen::at(rects, x, y), p, ball);
            }
            Prop::Tree { x, y, look } => art::tree(&mut Pen::at(rects, x, y), p, look),
            Prop::Lamp { x, y } => art::lamp(&mut Pen::at(rects, x, y), p),
            Prop::Fire { x, y } => art::fire(&mut Pen::at(rects, x, y), p, tick),
            Prop::Log { x, y } => art::log(&mut Pen::at(rects, x, y), p),
            Prop::Apartments { x, y } => {
                let residents: Vec<Resident> = residents(world)
                    .map(|(walker, agent, away)| Resident {
                        id: &walker.id,
                        agent,
                        away,
                        chosen: chosen == Some(&walker.id),
                    })
                    .collect();
                let size = art::apartments_height(at_home(world), y);
                let mut pen = Pen::at(rects, x, y - size.1);
                art::apartments(&mut pen, p, wardrobe, &residents, size);
            }
        });
    }
    for room in &plan.rooms {
        let foot = (room.y + room.h) * TILE;
        add(foot, &mut |rects| {
            art::front_wall(&mut Pen::at(rects, room.x * TILE, foot - 5), p, room);
        });
    }
    for critter in &world.critters {
        add(Critter::depth(critter, plan), &mut |rects| {
            art::critter(rects, p, critter, plan, tick);
        });
    }
    for (index, desk) in plan.desks.iter().enumerate() {
        let (x, y) = desk.at;
        let owner = world.desk_owner(index);
        let look = owner.map_or(index as u32 * 7, |member| hash(&member.id));
        add(y + 12, &mut |rects| {
            art::desk(
                &mut Pen::at(rects, x, y),
                p,
                look,
                owner.map(|member| member.state),
            );
        });
        let taken = owner
            .and_then(|member| world.walker(&member.id))
            .is_some_and(|walker| {
                !walker.walking()
                    && matches!(
                        walker.place,
                        Place::AtDesk(at) | Place::BesideDesk(at) if at == index
                    )
            });
        if !taken {
            add(y + 22, &mut |rects| {
                art::chair(&mut Pen::at(rects, x, y), p);
            });
        }
        let Some(member) = owner else {
            continue;
        };
        if member.state == State::Working {
            let moment = if member.away { 0 } else { tick };
            add(y + 12, &mut |rects| {
                art::code(&mut Pen::at(rects, x, y), look, moment);
            });
        }
        for robot in 0..i32::from(member.helpers.min(ROBOTS)) {
            // The three stand a little apart, not in a line.
            let dx = 34 + [0, -1, 5][robot as usize];
            let up = !member.away && (tick + robot as u32) % 2 == 1;
            add(y + 30 + robot, &mut |rects| {
                art::robot(&mut Pen::at(rects, x + dx, y + 4 + robot * 9), p, up);
                grey(rects, member.away);
            });
        }
        if member.commands > 0 {
            add(y + 20, &mut |rects| {
                let moment = if member.away { 0 } else { tick };
                art::server(&mut Pen::at(rects, x + 35, y + 4), p, moment);
                grey(rects, member.away);
            });
        }
    }
    for (walker, member) in present(world) {
        let feet = walker.y as i32;
        let at_desk = !walker.walking() && world.spot(walker.place).pose == Pose::AtDesk;
        if chosen == Some(&walker.id) && !at_desk {
            let (x, y) = (walker.x.round() as i32, walker.y.round() as i32);
            add(feet - 1, &mut |rects| {
                let mut pen = Pen::at(rects, x, y);
                pen.fill(p.ink, -7, -2, 14, 1);
                pen.fill(p.ink, -7, 2, 14, 1);
                pen.fill(p.ink, -9, -1, 2, 3);
                pen.fill(p.ink, 7, -1, 2, 3);
            });
        }
        add(feet, &mut |rects| {
            person(rects, world, p, wardrobe, walker, member);
            grey(rects, member.away);
        });
    }
    items.sort_by_key(|item| item.depth);

    // Over everything, in this order.
    let mut over = |draw: &mut dyn FnMut(&mut Vec<Rect>)| {
        let mut rects = Vec::new();
        draw(&mut rects);
        if !rects.is_empty() {
            items.push(Item {
                depth: i32::MAX,
                rects,
            });
        }
    };
    for room in &plan.rooms {
        let RoomKind::Team { id, .. } = room.kind else {
            continue;
        };
        let members = &world.cast.members;
        if !members.iter().any(|m| m.room == id && m.state.has_desk()) {
            // Nobody is in: the lights are off.
            over(&mut |rects| {
                Pen::at(rects, room.x * TILE, room.y * TILE).fill(
                    p.off,
                    3,
                    5,
                    room.w * TILE - 6,
                    room.h * TILE - 10,
                );
            });
        }
    }
    if p.dark() {
        for light in &plan.lights {
            over(&mut |rects| art::glow(&mut Pen::at(rects, light.x, light.y), *light));
        }
    }
    let mut flying = Vec::new();
    if !world.still {
        art::sky(&mut flying, p, plan, world.step);
    }
    // Each is its own small picture, not one as large as the scene.
    for group in
        flying.chunk_by(|one, two| (one.x - two.x).abs() < 12 && (one.y - two.y).abs() < 40)
    {
        over(&mut |rects| rects.extend_from_slice(group));
    }
    for (walker, member) in present(world).filter(|(walker, _)| !walker.walking()) {
        let sign = match member.state {
            State::Asking => Sign::Question,
            State::Blocked => Sign::Blocked,
            State::Unread => Sign::Envelope,
            State::Idle if member.review => Sign::Plan,
            _ => continue,
        };
        let (x, y) = (walker.x.round() as i32 - 6, walker.y.round() as i32 - 38);
        over(&mut |rects| {
            art::sign(&mut Pen::at(rects, x, y), sign);
            grey(rects, member.away);
        });
    }
    for (index, one) in &here {
        let spot = &plan.pastimes[*index];
        let Some(two) = spot
            .mate
            .filter(|mate| mate > index && spot.pastime == Some(Pastime::Chat))
            .and_then(|mate| here.get(&mate))
        else {
            continue;
        };
        if tick % 16 < 13 {
            let topic = hash(&one.id) % 7 + tick / 16;
            let speaker = if topic.is_multiple_of(2) { one } else { two };
            let (x, y) = (speaker.x.round() as i32 - 7, speaker.y.round() as i32 - 37);
            over(&mut |rects| art::talk(&mut Pen::at(rects, x, y), topic % 5, tick));
        }
    }
    items
}

fn grey(rects: &mut [Rect], away: bool) {
    if away {
        for rect in rects {
            rect.color = rect.color.greyed();
        }
    }
}

/// The people in sight, with their sessions.
fn present(world: &World) -> impl Iterator<Item = (&Walker, &Member)> {
    world
        .walkers
        .iter()
        .filter(|walker| !walker.indoors)
        .filter_map(|walker| Some((walker, world.cast.member(&walker.id)?)))
}

/// Those behind a lit window, in the order of the windows.
fn residents(world: &World) -> impl Iterator<Item = (&Walker, Agent, bool)> {
    world
        .walkers
        .iter()
        .filter(|walker| walker.indoors)
        .filter_map(|walker| {
            let member = world.cast.member(&walker.id)?;
            Some((walker, member.agent, member.away))
        })
}

/// Everyone who is or will be at home, so the building does not grow as they arrive.
fn at_home(world: &World) -> usize {
    world
        .walkers
        .iter()
        .filter(|walker| walker.indoors || walker.place == Place::Home)
        .count()
}

fn person(
    rects: &mut Vec<Rect>,
    world: &World,
    p: &Palette,
    wardrobe: &mut Wardrobe,
    walker: &Walker,
    member: &Member,
) {
    let look = wardrobe.person(&walker.id, Dress::Agent(member.agent));
    let (x, y) = (walker.x.round() as i32 - 8, walker.y.round() as i32 - 24);
    let mut pen = Pen::at(rects, x, y);
    let facing = |facing: Facing, step: usize| match facing {
        Facing::Down => (&look.front[step], false),
        Facing::Up => (&look.behind[step], false),
        Facing::Right => (&look.side[step], false),
        Facing::Left => (&look.side[step], true),
    };
    if walker.walking() {
        pen.fill(p.shadow, 3, 22, 10, 3);
        let (shape, mirrored) = facing(walker.facing, 1 + (walker.steps / 2 % 2) as usize);
        pen.stamp(shape, WIDTH, mirrored);
        return;
    }
    let spot = world.spot(walker.place);
    let tick = if member.away { 0 } else { world.tick() };
    if spot.pastime == Some(Pastime::Fish) {
        for index in 0..12 {
            pen.fill(rgb(0x8A6142), 13 + index, 15 - index / 2, 1, 1);
        }
        let bob = (tick % 2) as i32;
        pen.fill(rgba(0xFFFFFF, 140), 25, 9, 1, 14 + bob);
        pen.fill(RED, 24, 22 + bob, 3, 2);
    }
    match spot.pose {
        Pose::AtDesk => {
            // The seat is 16 right and 28 down from the desk.
            let mut pen = pen.moved(-8, -4);
            let typing = member.state == State::Working;
            let hand = if typing {
                (tick.wrapping_add(hash(&member.id)) % 2) as i32
            } else {
                0
            };
            pen.fill(look.shaded, 7, 10, 3, 8);
            pen.fill(look.shaded, 22, 10, 3, 8);
            pen.fill(look.skin, 8, 7 + hand, 3, 3);
            pen.fill(look.skin, 21, 8 - hand, 3, 3);
            pen.moved(8, 5).stamp(&look.back, WIDTH, false);
            art::chair(&mut pen, p);
        }
        Pose::Seated => {
            pen.stamp(&look.bust, WIDTH, false);
            pen.fill(super::palette::INK, 3, 18, 10, 6);
            for x in [4, 9] {
                pen.fill(look.trousers, x, 18, 3, 4);
                pen.fill(look.shoes, x, 22, 3, 1);
            }
            pen.fill(p.paper, 6, 15, 4, 3);
        }
        Pose::Standing => {
            pen.fill(p.shadow, 3, 22, 10, 3);
            let (shape, mirrored) = facing(spot.facing, 0);
            pen.stamp(shape, WIDTH, mirrored);
        }
    }
}

// ---- names -----------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct Label {
    pub text: String,
    /// Kept whole after a shortened text.
    pub after: String,
    pub phone: bool,
    /// The widest it runs, in art pixels.
    pub widest: i32,
    /// In art pixels: the middle of a name, or the left of a room's name.
    pub x: f32,
    pub y: f32,
    pub kind: LabelKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LabelKind {
    Room,
    Name,
    /// Pointed at or chosen: drawn over the others and longer.
    Chosen,
}

/// What names a session in the office, with "ext" for one in another terminal.
fn after(member: &Member) -> String {
    if member.state == State::Elsewhere {
        " · ext".to_owned()
    } else {
        String::new()
    }
}

/// The widest a name's tag gets, in art pixels, and the least it can always have.
const WIDEST: i32 = 90;
const SHORTEST: i32 = TILE * 3 - 5;

/// Names of people who stay where they are get the room up to the next one, so fewer are
/// shortened. Someone walking by changes nothing.
fn give_room(labels: &mut [Label], world: &World) {
    let still: Vec<(f32, f32)> = present(world)
        .filter(|(walker, _)| !walker.walking())
        .map(|(walker, _)| (walker.x, walker.y))
        .collect();
    for label in labels.iter_mut().filter(|l| l.kind == LabelKind::Name) {
        let own = still
            .iter()
            .position(|(x, y)| *x == label.x && (label.y - y - 5.).abs() < 2.);
        let Some(own) = own else { continue };
        let nearest = still
            .iter()
            .enumerate()
            .filter(|(index, (_, y))| *index != own && (y - still[own].1).abs() < 14.)
            .map(|(_, (x, _))| (x - label.x).abs() as i32)
            .min();
        label.widest = nearest.map_or(WIDEST, |far| (far - 5).clamp(SHORTEST, WIDEST));
    }
}

/// The room names with their counts, the people's names and "Home".
pub fn labels(world: &World, chosen: &[Option<&str>]) -> Vec<Label> {
    let is_chosen = |id: &str| chosen.contains(&Some(id));
    let mut labels = Vec::new();
    for room in &world.plan.rooms {
        let (left, taken, count) = match room.kind {
            RoomKind::Owner => {
                let waiting = world.cast.queue().len();
                (7, 50, waiting.to_string())
            }
            RoomKind::Team { id, lower, .. } => {
                let people = || world.cast.members.iter().filter(|m| m.room == id);
                let all = people().count();
                let here = people().filter(|m| m.state.has_desk()).count();
                let count = if here == all {
                    here.to_string()
                } else {
                    format!("{here} of {all}")
                };
                // Below the commons the door comes first.
                if lower {
                    (54, 96, count)
                } else {
                    (7, 50, count)
                }
            }
        };
        labels.push(Label {
            text: room.name.clone(),
            after: count,
            phone: false,
            widest: room.w * TILE - taken,
            x: (room.x * TILE + left) as f32,
            y: (room.y * TILE + 11) as f32,
            kind: LabelKind::Room,
        });
    }
    let mut last = Vec::new();
    for (walker, member) in present(world) {
        let chosen = is_chosen(&walker.id);
        let sitting = !walker.walking() && world.spot(walker.place).pose == Pose::AtDesk;
        let label = Label {
            text: member.name.clone(),
            after: after(member),
            phone: member.phone.is_some(),
            widest: if chosen { WIDEST } else { SHORTEST },
            x: walker.x,
            y: walker.y + if sitting { 6. } else { 5. },
            kind: if chosen {
                LabelKind::Chosen
            } else {
                LabelKind::Name
            },
        };
        if chosen { &mut last } else { &mut labels }.push(label);
    }
    give_room(&mut labels, world);
    let home = Home::of(world);
    let residents: Vec<_> = residents(world).collect();
    if !residents.is_empty() {
        labels.push(Label {
            text: format!("Home {}", residents.len()),
            after: String::new(),
            phone: false,
            widest: WIDEST,
            x: (home.left + 41) as f32,
            y: (home.top - 11) as f32,
            kind: LabelKind::Name,
        });
    }
    for (index, (walker, ..)) in residents.iter().enumerate() {
        if let Some(member) = world.cast.member(&walker.id).filter(|m| is_chosen(&m.id)) {
            let (x, y) = art::window(index);
            last.push(Label {
                text: member.name.clone(),
                after: String::new(),
                phone: member.phone.is_some(),
                widest: WIDEST,
                x: (home.left + x + 5) as f32,
                y: (home.top + y - 7) as f32,
                kind: LabelKind::Chosen,
            });
        }
    }
    labels.append(&mut last);
    labels
}

/// The apartment building's upper left corner.
struct Home {
    left: i32,
    top: i32,
}

impl Home {
    fn of(world: &World) -> Home {
        world
            .plan
            .props
            .iter()
            .find_map(|(_, prop)| match *prop {
                Prop::Apartments { x, y } => Some(Home {
                    left: x,
                    top: y - art::apartments_height(at_home(world), y).1,
                }),
                _ => None,
            })
            .unwrap_or(Home { left: 0, top: 0 })
    }
}

// ---- pointing ------------------------------------------------------------------------------

/// Where each session is in the picture: a person's middle, or a lit window's.
pub fn places(world: &World) -> Vec<(&str, f32, f32)> {
    let home = Home::of(world);
    let windows = residents(world).enumerate().map(|(index, (walker, ..))| {
        let (x, y) = art::window(index);
        let (x, y) = (home.left + x + 5, home.top + y + 5);
        (walker.id.as_str(), x as f32, y as f32)
    });
    present(world)
        .map(|(walker, _)| (walker.id.as_str(), walker.x, walker.y - 10.))
        .chain(windows)
        .collect()
}

/// The session at a place in the picture: a lit window, or the person furthest in front.
pub fn at(world: &World, x: f32, y: f32) -> Option<&str> {
    let home = Home::of(world);
    let window = residents(world).enumerate().find(|(index, _)| {
        let (left, top) = art::window(*index);
        let (dx, dy) = (x - (home.left + left) as f32, y - (home.top + top) as f32);
        (-1. ..10.).contains(&dx) && (-1. ..10.).contains(&dy)
    });
    if let Some((_, (walker, ..))) = window {
        return Some(&walker.id);
    }
    present(world)
        .filter(|(walker, _)| (walker.x - x).abs() < 11. && y > walker.y - 26. && y < walker.y + 9.)
        .max_by(|(one, _), (two, _)| one.y.total_cmp(&two.y))
        .map(|(walker, _)| walker.id.as_str())
}

/// The nearest session from `from` in a direction, preferring one straight ahead. Without
/// a start, someone waiting for the owner, else the first person.
pub fn next<'a>(world: &'a World, from: Option<&str>, facing: Facing) -> Option<&'a str> {
    let places = places(world);
    let start = from.and_then(|id| places.iter().find(|(other, ..)| *other == id).copied());
    let Some((id, x, y)) = start else {
        let waiting = world.cast.queue().first().map(|member| member.id.as_str());
        return waiting.or_else(|| places.first().map(|(id, ..)| *id));
    };
    places
        .into_iter()
        .filter(|(other, ..)| *other != id)
        .filter_map(|(other, ox, oy)| {
            let (dx, dy) = (ox - x, oy - y);
            let (ahead, aside) = match facing {
                Facing::Right => (dx, dy),
                Facing::Left => (-dx, dy),
                Facing::Down => (dy, dx),
                Facing::Up => (-dy, dx),
            };
            (ahead > 3.).then_some((other, ahead + aside.abs() * 2.))
        })
        .min_by(|(_, one), (_, two)| one.total_cmp(two))
        .map(|(other, _)| other)
}

#[cfg(test)]
mod tests {
    use hq_protocol::SessionInfo;
    use hq_signals::status::Status;

    use super::super::cast::Cast;
    use super::super::cast::tests::{elsewhere, session};
    use super::super::plan::tests::PANES;
    use super::super::seating::tests::cast_of;
    use super::*;
    use crate::theme::Theme;

    fn office(sessions: &[SessionInfo]) -> World {
        World::new(cast_of(sessions), PANES[0], false, 7)
    }

    fn in_room(id: &str, status: Status) -> SessionInfo {
        let mut session = session(id, status);
        session.group = Some(1);
        session
    }

    #[test]
    fn everyone_can_be_pointed_at_once() {
        let mut sessions: Vec<_> = (0..20)
            .map(|index| {
                let status = [Status::Working, Status::Done, Status::Inactive][index % 3];
                in_room(&format!("s{index:02}"), status)
            })
            .collect();
        sessions[0].external = elsewhere();
        let world = office(&sessions);
        let places = places(&world);
        assert_eq!(places.len(), sessions.len(), "each session exactly once");
        for (id, x, y) in &places {
            assert!(at(&world, *x, *y).is_some(), "{id} cannot be pointed at");
        }
        for (id, x, y) in places
            .iter()
            .filter(|(id, ..)| world.walker(id).is_some_and(|walker| walker.indoors))
        {
            assert_eq!(at(&world, *x, *y), Some(*id));
        }
        assert_eq!(at(&world, -50., -50.), None);
    }

    #[test]
    fn the_arrow_keys_reach_everyone() {
        let sessions: Vec<_> = (0..14)
            .map(|index| {
                let status = [
                    Status::Working,
                    Status::NeedsYou,
                    Status::Done,
                    Status::Inactive,
                ];
                in_room(&format!("s{index:02}"), status[index % 4])
            })
            .collect();
        let world = office(&sessions);
        let first = next(&world, None, Facing::Down).expect("someone");
        assert_eq!(first, "s01", "the longest wait first");
        let mut seen = std::collections::HashSet::from([first]);
        let mut open = vec![first];
        while let Some(id) = open.pop() {
            for facing in [Facing::Up, Facing::Down, Facing::Left, Facing::Right] {
                if let Some(other) = next(&world, Some(id), facing)
                    && seen.insert(other)
                {
                    open.push(other);
                }
            }
        }
        assert_eq!(seen.len(), sessions.len(), "{seen:?}");
        let empty = World::new(Cast::default(), PANES[0], false, 1);
        assert_eq!(next(&empty, None, Facing::Up), None);
    }

    #[test]
    fn names_tell_ext_and_phone_and_rooms_count_who_is_in() {
        let mut outside = in_room("outside", Status::Working);
        outside.external = elsewhere();
        let mut held = in_room("held", Status::Working);
        held.phone = Some("Phone".to_owned());
        let world = office(&[outside, held, in_room("gone", Status::Inactive)]);
        let labels = labels(&world, &[Some("gone")]);
        let label = |text: &str| {
            labels
                .iter()
                .find(|label| label.text == text)
                .unwrap_or_else(|| panic!("{text} in {labels:?}"))
        };
        assert_eq!(label("outside").after, " · ext");
        assert!(label("held").phone);
        assert_eq!(label("Web").after, "1 of 3");
        assert_eq!(label("Your office").after, "0");
        assert_eq!(label("Home 1").kind, LabelKind::Name);
        assert_eq!(label("gone").kind, LabelKind::Chosen);
    }

    #[test]
    fn each_state_draws_a_different_person() {
        let picture = |change: fn(&mut SessionInfo)| {
            let mut one = in_room("one", Status::Done);
            change(&mut one);
            let mut world = office(&[one]);
            world.critters.clear();
            let palette = Palette::of(&Theme::dark());
            items(&world, &palette, &mut Wardrobe::default(), None)
        };
        let looks = [
            picture(|s| s.status = Status::Working),
            picture(|s| s.status = Status::NeedsYou),
            picture(|s| {
                s.status = Status::NeedsYou;
                s.needs_reason = Some(hq_signals::event::NeedsReason::Question);
            }),
            picture(|s| s.status = Status::DoneUnread),
            picture(|_| {}),
            picture(|s| s.review = true),
            picture(|s| s.starting = true),
            picture(|s| s.external = elsewhere()),
            picture(|s| {
                s.status = Status::Inactive;
                s.live = false;
            }),
            picture(|s| s.background.agents = 1),
            picture(|s| s.background.commands = 1),
        ];
        for (index, one) in looks.iter().enumerate() {
            for (other, two) in looks.iter().enumerate().skip(index + 1) {
                assert_ne!(one, two, "looks {index} and {other}");
            }
        }
    }
}
