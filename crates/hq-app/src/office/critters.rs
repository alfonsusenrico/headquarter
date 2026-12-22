//! A cat, a dog, a robot vacuum and passing cars.

use std::collections::VecDeque;

use super::plan::{Plan, STREET, TILE, Tile};
use super::route::route;
use super::seating::Dice;

/// How far off the street a car waits, in art pixels.
const OUT_OF_SIGHT: i32 = 60;
pub const CAR_COLORS: usize = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Cat,
    Dog,
    Vacuum,
    Car {
        /// Drives to the left, in the upper lane.
        leftward: bool,
        color: usize,
        bus: bool,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Critter {
    pub kind: Kind,
    pub x: f32,
    pub y: f32,
    pub leftward: bool,
    tile: Tile,
    path: VecDeque<(f32, f32)>,
    wait_until: u32,
}

impl Critter {
    pub fn all(plan: &Plan, step: u32, dice: &mut Dice) -> Vec<Critter> {
        let mut critters: Vec<Critter> = [Kind::Cat, Kind::Vacuum, Kind::Dog]
            .into_iter()
            .filter_map(|kind| Critter::animal(kind, plan, step, dice))
            .collect();
        for (leftward, color, wait) in [(false, 0, 0), (true, 1, 132)] {
            critters.push(Critter {
                kind: Kind::Car {
                    leftward,
                    color,
                    bus: false,
                },
                x: Critter::entry(plan, leftward),
                y: 0.,
                leftward,
                tile: (0, 0),
                path: VecDeque::new(),
                wait_until: step + wait,
            });
        }
        critters
    }

    fn animal(kind: Kind, plan: &Plan, step: u32, dice: &mut Dice) -> Option<Critter> {
        let tiles: Vec<Tile> = (0..plan.height - STREET)
            .flat_map(|y| (0..plan.width).map(move |x| (x, y)))
            .filter(|tile| kind.roams(plan, *tile))
            .collect();
        let tile = *tiles.get(dice.roll(tiles.len()))?;
        let (x, y) = feet(tile);
        Some(Critter {
            kind,
            x,
            y,
            leftward: false,
            tile,
            path: VecDeque::new(),
            wait_until: step + dice.roll(36) as u32,
        })
    }

    fn entry(plan: &Plan, leftward: bool) -> f32 {
        if leftward {
            (plan.width * TILE + OUT_OF_SIGHT) as f32
        } else {
            -OUT_OF_SIGHT as f32
        }
    }

    pub fn walking(&self) -> bool {
        !self.path.is_empty()
    }

    /// What stands lower on the screen is drawn later.
    pub fn depth(&self, plan: &Plan) -> i32 {
        match self.kind {
            Kind::Car { leftward, .. } => (plan.height - i32::from(leftward)) * TILE,
            _ => self.y as i32,
        }
    }

    pub fn advance(&mut self, plan: &Plan, step: u32, dice: &mut Dice) {
        if let Kind::Car { leftward, .. } = self.kind {
            if step < self.wait_until {
                return;
            }
            self.x += if leftward { -9. } else { 9. };
            let end = (plan.width * TILE + OUT_OF_SIGHT + 10) as f32;
            if self.x > end || self.x < -(OUT_OF_SIGHT + 10) as f32 {
                self.x = Critter::entry(plan, leftward);
                self.wait_until = step + 108 + dice.roll(240) as u32;
                self.kind = Kind::Car {
                    leftward,
                    color: dice.roll(CAR_COLORS),
                    bus: dice.roll(4) == 0,
                };
            }
            return;
        }
        if self.path.is_empty() {
            if step >= self.wait_until {
                self.wander(plan, step, dice);
            }
            return;
        }
        let mut left = match self.kind {
            Kind::Vacuum => 2.,
            Kind::Cat => 3.,
            _ => 4.,
        };
        while let Some(&(x, y)) = self.path.front() {
            let (dx, dy) = (x - self.x, y - self.y);
            let far = dx.hypot(dy);
            if dx.abs() > 1. {
                self.leftward = dx < 0.;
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
        let rest = if self.kind == Kind::Vacuum {
            4
        } else {
            30 + dice.roll(84) as u32
        };
        self.wait_until = step + rest;
    }

    fn wander(&mut self, plan: &Plan, step: u32, dice: &mut Dice) {
        let (x, y) = self.tile;
        let near: Vec<Tile> = (y - 15..=y + 15)
            .flat_map(|j| (x - 15..=x + 15).map(move |i| (i, j)))
            .filter(|(i, j)| (i - x).abs() + (j - y).abs() < 16)
            .filter(|tile| tile.1 < plan.height - STREET && self.kind.roams(plan, *tile))
            .collect();
        let way = near
            .get(dice.roll(near.len()))
            .and_then(|to| route(plan, self.tile, *to));
        match way.as_deref() {
            Some([.., last]) => {
                self.tile = *last;
                self.path = way.into_iter().flatten().map(feet).collect();
            }
            _ => self.wait_until = step + 6,
        }
    }
}

impl Kind {
    fn roams(self, plan: &Plan, tile: Tile) -> bool {
        let area = match self {
            Kind::Dog => plan.is_outside(tile),
            Kind::Vacuum => plan.is_hall(tile),
            _ => !plan.is_outside(tile),
        };
        area && !plan.is_solid(tile)
    }
}

fn feet((x, y): Tile) -> (f32, f32) {
    ((x * TILE + 8) as f32, (y * TILE + 12) as f32)
}
