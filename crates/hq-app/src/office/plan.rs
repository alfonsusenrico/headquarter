//! The building (add-office-view D5): team rooms above and below shared commons, and a
//! quiet outside with one campfire, an apartment building and a street. Everything is
//! placed on tiles of 16 art pixels and fitted to the pane at a whole-number scale.

use std::collections::HashSet;

use hq_protocol::GroupColor;

use super::cast::Cast;
use super::pen::hash;

pub const TILE: i32 = 16;
/// The pavement and the two lanes at the bottom.
pub const STREET: i32 = 3;
/// The campfire and the apartment building each take a square this wide.
pub const CELL: i32 = 6;
/// Your office, the lounge, the courtyard and the games beside each other.
const COMMONS: i32 = 9;
const MIN_WIDTH: i32 = 36;
/// In a narrow pane the courtyard and the games go on a second line, this much lower.
const SECOND_LINE: i32 = 7;
const MIN_WIDTH_FOLDED: i32 = 23;
const OWNER_OFFICE: i32 = 11;
/// Lit windows beside each other in the apartment building.
pub const WINDOWS_ACROSS: i32 = 7;
/// Windows on top of each other before the building needs the campfire's place too.
const LOW_BUILDING: i32 = 8;

pub type Tile = (i32, i32);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Facing {
    Down,
    Up,
    Right,
    Left,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pose {
    Standing,
    /// At a desk, seen from behind.
    AtDesk,
    /// On a sofa, a bench or a log.
    Seated,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pastime {
    Chat,
    Fish,
    TableTennis,
    /// Coffee, an arcade game or the fire: nothing extra is drawn.
    Other,
}

/// Where a person can be. `at` is where their feet are, in art pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Spot {
    pub tile: Tile,
    pub at: (i32, i32),
    pub facing: Facing,
    pub pose: Pose,
    pub pastime: Option<Pastime>,
    /// The other person's spot, for what two people do together.
    pub mate: Option<usize>,
}

impl Spot {
    fn new(tile: Tile, at: (i32, i32), facing: Facing, pose: Pose) -> Spot {
        Spot {
            tile,
            at,
            facing,
            pose,
            pastime: None,
            mate: None,
        }
    }

    fn standing(tile: Tile, facing: Facing) -> Spot {
        let at = (tile.0 * TILE + 8, tile.1 * TILE + 14);
        Spot::new(tile, at, facing, Pose::Standing)
    }

    fn doing(self, pastime: Pastime) -> Spot {
        Spot {
            pastime: Some(pastime),
            ..self
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Desk {
    /// Index into [`Plan::rooms`].
    pub room: usize,
    pub at: (i32, i32),
    pub seat: Spot,
    /// Standing in front of the desk.
    pub beside: Spot,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RoomKind {
    Team {
        id: Option<i64>,
        color: Option<GroupColor>,
        /// The first desk's tile from the room's left wall, and the tiles all desks take.
        desks_from: i32,
        desks_across: i32,
        /// Below the commons, so the door is in the upper wall.
        lower: bool,
        /// The left tile of the door.
        door: i32,
    },
    Owner,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomPlan {
    pub kind: RoomKind,
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

/// The office building's outer walls. `gate` is the upper tile of its way out, on the right.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Building {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub gate: i32,
}

/// Things that stand in the scene, at a place in art pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Prop {
    OwnerDesk {
        x: i32,
        y: i32,
    },
    Sofa {
        x: i32,
        y: i32,
    },
    CoffeeTable {
        x: i32,
        y: i32,
    },
    CoffeeBar {
        x: i32,
        y: i32,
    },
    Pond {
        x: i32,
        y: i32,
    },
    Bench {
        x: i32,
        y: i32,
    },
    Arcade {
        x: i32,
        y: i32,
        second: bool,
    },
    TennisTable {
        x: i32,
        y: i32,
        players: (usize, usize),
    },
    Tree {
        x: i32,
        y: i32,
        look: u32,
    },
    Lamp {
        x: i32,
        y: i32,
    },
    Fire {
        x: i32,
        y: i32,
    },
    Log {
        x: i32,
        y: i32,
    },
    Apartments {
        x: i32,
        y: i32,
    },
}

/// Drawn on the ground once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ground {
    Flowers { x: i32, y: i32, look: u32 },
    Campfire { x: i32, y: i32 },
    Lounge { x: i32, y: i32 },
    Courtyard { x: i32, y: i32 },
    Games { x: i32, y: i32 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Light {
    pub x: i32,
    pub y: i32,
    pub radius: i32,
    pub warm: bool,
}

/// Which walkable area a tile belongs to; people pass between areas only through gates.
const OUTSIDE: i32 = 0;
const HALL: i32 = -1;

#[derive(Debug, Clone)]
pub struct Plan {
    /// The scene's size in tiles.
    pub width: i32,
    pub height: i32,
    /// Device pixels per art pixel.
    pub scale: i32,
    pub building: Building,
    pub rooms: Vec<RoomPlan>,
    pub desks: Vec<Desk>,
    /// Places in "Your office", nearest to the desk first.
    pub queue: Vec<Spot>,
    pub pastimes: Vec<Spot>,
    /// Places on the path, for sessions running in another terminal.
    pub outside: Vec<Spot>,
    pub home: Spot,
    pub props: Vec<(i32, Prop)>,
    pub ground: Vec<Ground>,
    pub indoors: Vec<Ground>,
    pub lights: Vec<Light>,
    area: Vec<i32>,
    solid: Vec<bool>,
    gates: HashSet<(Tile, Tile)>,
    /// The path's right end.
    path_to: i32,
}

/// The pane in device pixels, and the display's scale factor.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    pub width: i32,
    pub height: i32,
    pub factor: f32,
}

/// A team room before it has a place.
#[derive(Debug, Clone)]
struct Wanted {
    index: usize,
    desks: i32,
    across: i32,
    rows: i32,
    width: i32,
}

/// Two rows of rooms for one way of arranging the desks.
struct Arrangement {
    upper: Vec<Wanted>,
    lower: Vec<Wanted>,
    upper_height: i32,
    lower_height: i32,
    width: i32,
    /// Tiles from one desk to the next.
    pitch: i32,
    /// The commons take two lines.
    folded: bool,
}

fn ceil_div(a: i32, b: i32) -> i32 {
    (a + b - 1).div_euclid(b)
}

fn arrange(cast: &Cast, pitch: i32, most_across: i32, folded: bool) -> Arrangement {
    let wanted: Vec<Wanted> = cast
        .rooms
        .iter()
        .enumerate()
        .map(|(index, room)| {
            let people = || cast.members.iter().filter(|m| m.room == room.id);
            let all = people().count() as i32;
            let here = people().filter(|m| m.state.has_desk()).count() as i32;
            // A desk for everyone in, and one spare for someone coming back.
            let desks = all.min(here + 1).max(1);
            let rows = ceil_div(desks, most_across);
            let across = ceil_div(desks, rows);
            let margin = if pitch > 3 { 1 } else { 2 };
            Wanted {
                index,
                desks,
                across,
                rows,
                width: (across * pitch + margin).max(9),
            }
        })
        .collect();
    let width = |row: &[Wanted]| row.iter().map(|room| room.width).sum::<i32>();
    // Rooms below the commons are wider: their door is in the wall with the desks.
    let lowered = |row: &[Wanted]| -> Vec<Wanted> {
        row.iter()
            .map(|room| Wanted {
                width: (room.width + 2).max(11),
                ..room.clone()
            })
            .collect()
    };
    let split = (wanted.len().min(1)..=wanted.len())
        .min_by_key(|split| {
            let (upper, lower) = wanted.split_at(*split);
            width(upper).max(width(&lowered(lower)))
        })
        .unwrap_or(0);
    let (upper, lower) = wanted.split_at(split);
    let (upper, lower) = (upper.to_vec(), lowered(lower));
    let height = |row: &[Wanted]| {
        row.iter()
            .map(|room| room.rows)
            .max()
            .map_or(0, |r| 2 + 4 * r)
    };
    Arrangement {
        upper_height: height(&upper),
        lower_height: height(&lower),
        width: width(&upper).max(width(&lower)).max(if folded {
            MIN_WIDTH_FOLDED
        } else {
            MIN_WIDTH
        }),
        upper,
        lower,
        pitch,
        folded,
    }
}

impl Arrangement {
    fn commons(&self) -> i32 {
        COMMONS + if self.folded { SECOND_LINE } else { 0 }
    }

    fn needs(&self) -> (i32, i32) {
        (
            self.width + CELL + 2,
            self.upper_height + self.lower_height + self.commons() + 2 + STREET,
        )
    }
}

impl Plan {
    /// The office for these people in a pane this large, `zoom` steps from the fitted scale.
    pub fn new(cast: &Cast, frame: Frame, zoom: i32) -> Plan {
        let (pane_w, pane_h) = (frame.width.max(1), frame.height.max(1));
        let fitting = |arrangement: &Arrangement| {
            let (w, h) = arrangement.needs();
            (pane_w / (w * TILE)).min(pane_h / (h * TILE))
        };
        // Never smaller than one point per art pixel: below that the pane shows a part.
        let smallest = (frame.factor.ceil() as i32).max(1);
        let hidden = |arrangement: &Arrangement| {
            let (w, h) = arrangement.needs();
            let over = |tiles: i32, pane: i32| (tiles - pane / (TILE * smallest)).max(0);
            over(w, pane_w) + over(h, pane_h)
        };
        let shape = f64::from(pane_w) / f64::from(pane_h);
        let score = |arrangement: &Arrangement| {
            let (w, h) = arrangement.needs();
            f64::from(fitting(arrangement).max(smallest)) * 1e4
                - f64::from(hidden(arrangement)) * 1e3
                - f64::from(h - 2 - STREET) * 20.
                + f64::from(arrangement.pitch) * 10.
                - (f64::from(w) / f64::from(h) - shape).abs()
        };
        let mut best = arrange(cast, 4, 2, false);
        for folded in [false, true] {
            for pitch in [4, 3] {
                for most_across in 2..=9 {
                    let other = arrange(cast, pitch, most_across, folded);
                    if score(&other) > score(&best) {
                        best = other;
                    }
                }
            }
        }
        let fitted = fitting(&best).max(smallest);
        let scale = (fitted + zoom).max(1);
        let laid_out = scale.min(fitted) * TILE;
        let (need_w, need_h) = best.needs();
        let width = ceil_div(pane_w, laid_out).max(need_w);
        let height = ceil_div(pane_h, laid_out).max(need_h);

        // Spare room goes to the building first, then to the grass.
        let (spare_w, mut spare_h) = (width - need_w, height - need_h);
        let building_w = best.width + (spare_w - (spare_w / 3).min(5)).min(12);
        let commons = best.commons() + ceil_div(spare_h, 2).min(3);
        spare_h -= commons - best.commons();
        let upper_h = best.upper_height + i32::from(spare_h > 0 && best.upper_height > 0);
        spare_h -= upper_h - best.upper_height;
        let lower_h = best.lower_height + i32::from(spare_h > 0 && best.lower_height > 0);
        spare_h -= lower_h - best.lower_height;

        let tiles = (width * height) as usize;
        let (x, y) = (1, 1 + spare_h.max(0) / 2);
        let commons_y = y + upper_h;
        let slack = (commons - best.commons()) / 2;
        let office_y = commons_y + 1 + slack;
        let mut plan = Plan {
            width,
            height,
            scale,
            building: Building {
                x,
                y,
                w: building_w,
                h: upper_h + commons + lower_h,
                gate: office_y + 4,
            },
            rooms: Vec::new(),
            desks: Vec::new(),
            queue: Vec::new(),
            pastimes: Vec::new(),
            outside: Vec::new(),
            home: Spot::standing((0, 0), Facing::Up),
            props: Vec::new(),
            ground: Vec::new(),
            indoors: Vec::new(),
            lights: Vec::new(),
            area: vec![OUTSIDE; tiles],
            solid: vec![false; tiles],
            gates: HashSet::new(),
            path_to: 0,
        };
        let building = plan.building;
        plan.mark(building.x, building.y, building.w, building.h, HALL);
        plan.block(0, height - 2, width, 2);
        plan.team_rooms(cast, &best.upper, best.pitch, y, upper_h, false);
        plan.team_rooms(
            cast,
            &best.lower,
            best.pitch,
            commons_y + commons,
            lower_h,
            true,
        );
        plan.owner_office(x + 1, office_y);
        let from = x + 1 + OWNER_OFFICE + 1;
        // The three areas take 22 tiles; what is left is shared around them.
        let gap = f64::from(x + building_w - 1 - from - 22) / 3.;
        let place = |tiles: i32, gaps: f64| from + tiles + (gap * gaps).round() as i32;
        let commons_top = commons_y + 2 + slack;
        if best.folded {
            plan.lounge(from + (x + building_w - 1 - from - 8) / 2, commons_top);
            let gap = (building_w - 2 - 14) / 3;
            let second = commons_top + SECOND_LINE;
            plan.courtyard(x + 1 + gap, second);
            plan.games(x + building_w - 1 - gap - 7, second);
        } else {
            plan.lounge(place(0, 0.5), commons_top);
            plan.courtyard(place(8, 1.5), commons_top);
            plan.games(place(15, 2.5), commons_top);
        }
        for row in [building.gate, building.gate + 1] {
            let wall = building.x + building.w;
            plan.gate((wall - 1, row), (wall, row));
        }
        plan.outdoors(cast.members.len() as i32);
        plan
    }

    fn index(&self, (x, y): Tile) -> Option<usize> {
        (x >= 0 && y >= 0 && x < self.width && y < self.height)
            .then(|| (y * self.width + x) as usize)
    }

    fn area(&self, tile: Tile) -> Option<i32> {
        self.index(tile).map(|index| self.area[index])
    }

    pub fn is_outside(&self, tile: Tile) -> bool {
        self.area(tile) == Some(OUTSIDE)
    }

    pub fn is_hall(&self, tile: Tile) -> bool {
        self.area(tile) == Some(HALL)
    }

    pub fn is_solid(&self, tile: Tile) -> bool {
        self.index(tile).is_none_or(|index| self.solid[index])
    }

    /// Whether a person can step from a tile to the one beside it.
    pub fn connects(&self, from: Tile, to: Tile) -> bool {
        self.area(from) == self.area(to) || self.gates.contains(&(from, to))
    }

    fn each(&mut self, x: i32, y: i32, w: i32, h: i32, mut change: impl FnMut(&mut Plan, usize)) {
        for row in y..y + h {
            for column in x..x + w {
                if let Some(index) = self.index((column, row)) {
                    change(self, index);
                }
            }
        }
    }

    fn mark(&mut self, x: i32, y: i32, w: i32, h: i32, area: i32) {
        self.each(x, y, w, h, |plan, index| plan.area[index] = area);
    }

    fn block(&mut self, x: i32, y: i32, w: i32, h: i32) {
        self.each(x, y, w, h, |plan, index| plan.solid[index] = true);
    }

    fn gate(&mut self, one: Tile, two: Tile) {
        self.gates.insert((one, two));
        self.gates.insert((two, one));
    }

    fn room(&mut self, room: RoomPlan) -> usize {
        let index = self.rooms.len();
        self.mark(room.x, room.y, room.w, room.h, index as i32 + 1);
        // The wall takes the two upper tiles.
        self.block(room.x, room.y, room.w, 2);
        self.rooms.push(room);
        index
    }

    fn prop(&mut self, depth: i32, prop: Prop) {
        self.props.push((depth, prop));
    }

    /// Two places for something people do together.
    fn pair(&mut self, pastime: Pastime, one: Spot, two: Spot) {
        let first = self.pastimes.len();
        for (spot, mate) in [(one, first + 1), (two, first)] {
            self.pastimes.push(Spot {
                mate: Some(mate),
                ..spot.doing(pastime)
            });
        }
    }

    fn team_rooms(&mut self, cast: &Cast, row: &[Wanted], pitch: i32, y: i32, h: i32, lower: bool) {
        let mut x = self.building.x;
        let mut spare = self.building.w - row.iter().map(|room| room.width).sum::<i32>();
        for (position, wanted) in row.iter().enumerate() {
            let extra = ceil_div(spare, (row.len() - position) as i32);
            spare -= extra;
            let w = wanted.width + extra;
            let door = if lower { x + 1 } else { x + w / 2 - 1 };
            let desks_across = wanted.across * pitch - (pitch - 2);
            // Below, the door takes the left of the wall the desks stand at.
            let from = if lower { x + 3 } else { x + 1 };
            let desks_from = from - x + ((x + w - 1 - from - desks_across) / 2).max(0);
            let source = &cast.rooms[wanted.index];
            let room = self.room(RoomPlan {
                kind: RoomKind::Team {
                    id: source.id,
                    color: source.color,
                    desks_from,
                    desks_across,
                    lower,
                    door,
                },
                name: source.name.clone(),
                x,
                y,
                w,
                h,
            });
            for column in [door, door + 1] {
                if lower {
                    self.each(column, y, 1, 2, |plan, index| plan.solid[index] = false);
                    self.gate((column, y - 1), (column, y));
                } else {
                    self.gate((column, y + h - 1), (column, y + h));
                }
            }
            for desk in 0..wanted.desks {
                let tx = x + desks_from + (desk % wanted.across) * pitch;
                let ty = y + 2 + (desk / wanted.across) * 4;
                self.block(tx, ty, 2, 2);
                let at = (tx * TILE, ty * TILE);
                let tile = (tx, ty + 1);
                self.desks.push(Desk {
                    room,
                    at,
                    seat: Spot::new(tile, (at.0 + 16, at.1 + 28), Facing::Up, Pose::AtDesk),
                    beside: Spot::new(tile, (at.0 + 16, at.1 + 31), Facing::Down, Pose::Standing),
                });
            }
            x += w;
        }
    }

    fn owner_office(&mut self, x: i32, y: i32) {
        self.room(RoomPlan {
            kind: RoomKind::Owner,
            name: "Your office".to_owned(),
            x,
            y,
            w: OWNER_OFFICE,
            h: 7,
        });
        for row in [y + 4, y + 5] {
            let wall = x + OWNER_OFFICE;
            self.gate((wall - 1, row), (wall, row));
        }
        let desk = x + OWNER_OFFICE / 2 - 1;
        self.block(desk - 1, y + 3, 4, 1);
        let top = (y + 3) * TILE - 10;
        self.prop(
            top + 10,
            Prop::OwnerDesk {
                x: desk * TILE - 16,
                y: top,
            },
        );
        for row in 0..2 {
            for place in 0..(OWNER_OFFICE - 1) / 3 {
                let tile = (x + 1 + place * 3 + row, y + 5 + row);
                self.queue.push(Spot::standing(tile, Facing::Up));
            }
        }
        self.queue
            .sort_by_key(|spot| (spot.tile.1, (spot.tile.0 - desk).abs()));
    }

    fn lounge(&mut self, x: i32, y: i32) {
        let (left, sofa) = (x * TILE, (y + 1) * TILE);
        self.indoors.push(Ground::Lounge {
            x: left,
            y: y * TILE,
        });
        self.block(x, y + 1, 5, 1);
        self.prop(
            sofa + 8,
            Prop::Sofa {
                x: left + 2,
                y: sofa,
            },
        );
        let seat = |tile_x, at_x| {
            let at = (left + at_x, sofa + 20);
            Spot::new((tile_x, y + 1), at, Facing::Down, Pose::Seated)
        };
        self.pair(Pastime::Chat, seat(x, 18), seat(x + 3, 66));
        self.block(x + 3, y + 4, 1, 1);
        let table = (y + 4) * TILE;
        self.prop(
            table + 13,
            Prop::CoffeeTable {
                x: left + 46,
                y: table,
            },
        );
        let by_table = |tile_x, at_x, facing| {
            let at = (left + at_x, table + 14);
            Spot::new((tile_x, y + 4), at, facing, Pose::Standing)
        };
        self.pair(
            Pastime::Chat,
            by_table(x + 1, 31, Facing::Right),
            by_table(x + 5, 83, Facing::Left),
        );
        self.block(x + 6, y + 1, 2, 1);
        let bar = (x + 6) * TILE - 4;
        self.prop(
            (y + 2) * TILE,
            Prop::CoffeeBar {
                x: bar,
                y: y * TILE + 8,
            },
        );
        let at = (bar + 16, (y + 2) * TILE + 15);
        let coffee = Spot::new((x + 6, y + 2), at, Facing::Up, Pose::Standing);
        self.pastimes.push(coffee.doing(Pastime::Other));
    }

    fn courtyard(&mut self, x: i32, y: i32) {
        let (left, top) = (x * TILE, y * TILE);
        self.block(x + 1, y + 1, 2, 1);
        self.block(x + 4, y + 1, 2, 2);
        self.block(x, y + 4, 5, 1);
        self.indoors.push(Ground::Courtyard { x: left, y: top });
        let look = 11;
        self.prop(
            top + 30,
            Prop::Tree {
                x: left + 28,
                y: top + 34,
                look,
            },
        );
        self.prop(top + 20, Prop::Pond { x: left, y: top });
        let at = (left + 46, top + 56);
        let fishing = Spot::new((x + 3, y + 3), at, Facing::Right, Pose::Standing);
        self.pastimes.push(fishing.doing(Pastime::Fish));
        let bench = (y + 4) * TILE;
        self.prop(
            bench + 6,
            Prop::Bench {
                x: left + 12,
                y: bench - 4,
            },
        );
        let seat = |tile_x, at_x| {
            let at = (left + at_x, bench + 19);
            Spot::new((tile_x, y + 4), at, Facing::Down, Pose::Seated)
        };
        self.pair(Pastime::Chat, seat(x + 1, 26), seat(x + 4, 74));
    }

    fn games(&mut self, x: i32, y: i32) {
        self.indoors.push(Ground::Games {
            x: x * TILE,
            y: y * TILE,
        });
        for second in [false, true] {
            let column = x + 1 + if second { 3 } else { 0 };
            let left = column * TILE;
            self.block(column, y + 1, 2, 1);
            self.prop(
                (y + 2) * TILE,
                Prop::Arcade {
                    x: left + 4,
                    y: (y + 2) * TILE - 36,
                    second,
                },
            );
            let at = (left + 16, (y + 2) * TILE + 13);
            let playing = Spot::new((column, y + 2), at, Facing::Up, Pose::Standing);
            self.pastimes.push(playing.doing(Pastime::Other));
        }
        let table = x + 2;
        let (left, top) = (table * TILE, (y + 4) * TILE + 2);
        self.block(table, y + 4, 3, 1);
        let players = (self.pastimes.len(), self.pastimes.len() + 1);
        let player = |tile_x, at_x, facing| {
            let at = (left + at_x, top + 14);
            Spot::new((tile_x, y + 4), at, facing, Pose::Standing)
        };
        self.pair(
            Pastime::TableTennis,
            player(table - 1, -9, Facing::Right),
            player(table + 3, 57, Facing::Left),
        );
        self.prop(
            top + 13,
            Prop::TennisTable {
                x: left,
                y: top,
                players,
            },
        );
    }

    fn outdoors(&mut self, people: i32) {
        let building = self.building;
        let from = building.x + building.w + 1;
        let x = from + ((self.width - from - CELL) / 2).max(0);
        let y = self.height - STREET - CELL;
        self.path_to = x + 3;

        self.block(x, y, CELL, 5);
        let door = (y + 5) * TILE;
        self.home = Spot::new(
            (x + 3, y + 5),
            (x * TILE + 48, door + 8),
            Facing::Up,
            Pose::Standing,
        );
        let (left, foot) = (x * TILE + 7, door);
        self.prop(foot, Prop::Apartments { x: left, y: foot });
        self.lights.push(Light {
            x: left + 41,
            y: foot - 6,
            radius: 30,
            warm: false,
        });
        let mut taken = vec![(x, y - 1)];
        let fire = y - CELL - 2;
        if fire >= 0 && people <= LOW_BUILDING * WINDOWS_ACROSS {
            self.campfire(x, fire);
            taken.push((x, fire));
        }
        for ty in 0..self.height - STREET - 1 {
            for tx in 0..self.width {
                let near =
                    |(i, j): &Tile| (*i..i + CELL).contains(&tx) && (*j..=j + CELL).contains(&ty);
                if !self.is_outside((tx, ty))
                    || self.is_path((tx, ty))
                    || self.is_path((tx - 1, ty))
                    || taken.iter().any(near)
                {
                    continue;
                }
                let look = hash(&format!("{tx}/{ty}"));
                let (px, py) = (tx * TILE, ty * TILE);
                if tx % 2 == 0
                    && ty % 2 == 0
                    && look.is_multiple_of(7)
                    && self.is_outside((tx, ty + 1))
                {
                    self.block(tx, ty, 1, 1);
                    let tree = Prop::Tree {
                        x: px + 4 + (look % 9) as i32,
                        y: py + 14,
                        look: look >> 4,
                    };
                    self.prop(py + 14, tree);
                } else if look.is_multiple_of(23) {
                    self.ground.push(Ground::Flowers { x: px, y: py, look });
                }
            }
        }
        for tx in (5..self.width).step_by(14) {
            let (px, py) = (tx * TILE + 8, (self.height - STREET) * TILE + 13);
            self.prop(py, Prop::Lamp { x: px, y: py });
            self.lights.push(Light {
                x: px + 1,
                y: py - 24,
                radius: 26,
                warm: false,
            });
        }
        // Down from the gate, away from the door itself and from the way home.
        let column = building.x + building.w;
        let mut path: Vec<Tile> = (building.gate + 3..self.height - STREET - 1)
            .map(|row| (column, row))
            .collect();
        path.push((column, self.height - STREET - 1));
        path.push((column, building.gate - 1));
        self.outside = path
            .into_iter()
            .filter(|tile| !self.is_solid(*tile) && self.is_outside(*tile))
            .step_by(2)
            .map(|tile| Spot::standing(tile, Facing::Down))
            .collect();
    }

    fn campfire(&mut self, x: i32, y: i32) {
        let (left, top) = (x * TILE, y * TILE);
        self.block(x + 2, y + 2, 2, 2);
        self.ground.push(Ground::Campfire { x: left, y: top });
        self.prop(
            top + 60,
            Prop::Fire {
                x: left + 38,
                y: top + 44,
            },
        );
        self.prop(
            top + 28,
            Prop::Log {
                x: left + 30,
                y: top + 22,
            },
        );
        let log = Spot::new(
            (x + 3, y + 1),
            (left + 48, top + 33),
            Facing::Down,
            Pose::Seated,
        );
        self.pastimes.push(log.doing(Pastime::Other));
        let by_fire = |tile_x, at_x, facing| {
            let at = (left + at_x, top + 62);
            Spot::new((tile_x, y + 3), at, facing, Pose::Standing)
        };
        self.pair(
            Pastime::Chat,
            by_fire(x + 1, 20, Facing::Right),
            by_fire(x + 4, 78, Facing::Left),
        );
        self.lights.push(Light {
            x: left + 48,
            y: top + 50,
            radius: 54,
            warm: true,
        });
    }

    /// Whether a tile is on the way from the gate to the apartment building.
    pub fn is_path(&self, (x, y): Tile) -> bool {
        let column = self.building.x + self.building.w;
        let row = self.height - STREET - 1;
        (x == column && (self.building.gate..=row).contains(&y))
            || (y == row && (column..=self.path_to).contains(&x))
    }
}

#[cfg(test)]
pub mod tests {
    use std::collections::HashMap;

    use hq_signals::status::Status;

    use super::super::cast::tests::{group, session};
    use super::super::route::route;
    use super::*;

    pub const PANES: [Frame; 7] = [
        pane(1436, 914, 2.),
        pane(1160, 850, 2.),
        pane(1640, 1030, 1.),
        pane(820, 650, 1.25),
        pane(400, 760, 2.),
        pane(2200, 1300, 2.),
        pane(567, 1063, 2.),
    ];

    const fn pane(width: i32, height: i32, factor: f32) -> Frame {
        Frame {
            width: (width as f32 * factor) as i32,
            height: (height as f32 * factor) as i32,
            factor,
        }
    }

    /// `groups` groups and an ungrouped lot sharing `people`, `share` of every 4 working.
    pub fn cast(people: usize, groups: i64, share: usize) -> Cast {
        let sessions: Vec<_> = (0..people)
            .map(|index| {
                let status = if index % 4 < share {
                    Status::Working
                } else {
                    Status::Inactive
                };
                let mut session = session(&format!("s{index}"), status);
                session.created_at = index as u64;
                session.group = Some(index as i64 % (groups + 1)).filter(|id| *id > 0);
                session
            })
            .collect();
        let groups: Vec<_> = (1..=groups)
            .map(|id| group(id, &format!("Group {id}")))
            .collect();
        Cast::of(&sessions, &groups, &HashMap::new())
    }

    fn every_plan(mut check: impl FnMut(&Cast, &Plan, &str)) {
        for frame in PANES {
            for (people, groups, share) in [
                (0, 0, 0),
                (0, 2, 0),
                (1, 0, 4),
                (16, 3, 3),
                (30, 4, 1),
                (30, 4, 4),
                (90, 6, 1),
            ] {
                let cast = cast(people, groups, share);
                let plan = Plan::new(&cast, frame, 0);
                check(
                    &cast,
                    &plan,
                    &format!("{people} people, {groups} groups, {frame:?}"),
                );
            }
        }
    }

    #[test]
    fn everyone_in_has_a_desk_and_nothing_overlaps() {
        every_plan(|cast, plan, name| {
            for (index, room) in cast.rooms.iter().enumerate() {
                let here = cast
                    .members
                    .iter()
                    .filter(|m| m.room == room.id && m.state.has_desk())
                    .count();
                let place = plan.rooms.iter().position(
                    |plan| matches!(plan.kind, RoomKind::Team { id, .. } if id == room.id),
                );
                let place = place.unwrap_or_else(|| panic!("{name}: room {index} is missing"));
                let desks = plan.desks.iter().filter(|desk| desk.room == place).count();
                assert!(desks >= here, "{name}: {desks} desks for {here}");
            }
            let mut taken = HashSet::new();
            for desk in &plan.desks {
                let room = &plan.rooms[desk.room];
                let (x, y) = (desk.at.0 / TILE, desk.at.1 / TILE);
                for tile in [(x, y), (x + 1, y), (x, y + 1), (x + 1, y + 1)] {
                    assert!(taken.insert(tile), "{name}: two desks at {tile:?}");
                    let inside = tile.0 > room.x - 1
                        && tile.0 < room.x + room.w
                        && tile.1 >= room.y + 2
                        && tile.1 < room.y + room.h;
                    assert!(inside, "{name}: desk outside its room at {tile:?}");
                }
            }
            for (index, one) in plan.rooms.iter().enumerate() {
                for two in &plan.rooms[index + 1..] {
                    let apart = one.x + one.w <= two.x
                        || two.x + two.w <= one.x
                        || one.y + one.h <= two.y
                        || two.y + two.h <= one.y;
                    assert!(apart, "{name}: {} and {} overlap", one.name, two.name);
                }
            }
        });
    }

    #[test]
    fn every_place_can_be_reached_from_home() {
        every_plan(|_, plan, name| {
            let seats = plan.desks.iter().flat_map(|desk| [desk.seat, desk.beside]);
            let spots = seats
                .chain(plan.queue.iter().copied())
                .chain(plan.pastimes.iter().copied())
                .chain(plan.outside.iter().copied());
            for spot in spots {
                assert!(
                    route(plan, plan.home.tile, spot.tile).is_some(),
                    "{name}: no way to {:?}",
                    spot.tile
                );
            }
            assert!(!plan.outside.is_empty(), "{name}: nowhere to wait outside");
            assert_eq!(plan.queue.len(), 6, "{name}");
        });
    }

    #[test]
    fn the_whole_office_shows_at_the_usual_window_size() {
        let frame = PANES[0];
        let plan = Plan::new(&cast(16, 3, 3), frame, 0);
        assert_eq!(plan.scale, 4);
        assert!((plan.width - 1) * TILE * plan.scale < frame.width);
        assert!((plan.height - 1) * TILE * plan.scale < frame.height);
        // Zooming in leaves the building as it is.
        let closer = Plan::new(&cast(16, 3, 3), frame, 2);
        assert_eq!(closer.scale, 6);
        assert_eq!(closer.building, plan.building);
        assert_eq!(Plan::new(&cast(16, 3, 3), frame, -9).scale, 1);
    }

    #[test]
    fn a_narrow_window_shows_the_whole_office_too() {
        // Half of a MacBook's screen, beside the sidebar.
        let frame = PANES[6];
        let plan = Plan::new(&cast(16, 2, 3), frame, 0);
        assert!(plan.width * TILE * plan.scale < frame.width + TILE * plan.scale);
        assert!(plan.height * TILE * plan.scale < frame.height + TILE * plan.scale);
    }

    #[test]
    fn pairs_know_each_other() {
        let plan = Plan::new(&cast(4, 1, 4), PANES[0], 0);
        for (index, spot) in plan.pastimes.iter().enumerate() {
            if let Some(mate) = spot.mate {
                assert_eq!(plan.pastimes[mate].mate, Some(index));
                assert_eq!(plan.pastimes[mate].pastime, spot.pastime);
            }
        }
    }
}
