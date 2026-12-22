//! The office's things (add-office-view D6): the ground, rooms, furniture and animals, as
//! rectangles in art pixels. Sizes and places here are the artwork itself.

use super::cast::State;
use super::critters::{CAR_COLORS, Critter, Kind};
use super::palette::{
    AMBER, CREAM, INK, LEAF, MINT, PALE, Palette, RED, SCREEN, SKY_BLUE, VIOLET, WHITE,
};
use super::pen::{Color, Pen, Rect, hash, rgb, rgba};
use super::people::{Dress, Person, Wardrobe, glimpse};
use super::plan::{Ground, Light, Plan, RoomKind, RoomPlan, STREET, TILE, WINDOWS_ACROSS};

const GREEN: Color = rgb(0x2F9E86);
const PINK: Color = rgb(0xF5C2E7);
const YELLOW: Color = rgb(0xF9E2AF);
const GLASS: Color = rgb(0xBFE3F7);
const BLUE: Color = rgb(0x5B84E8);
const DEEP_BLUE: Color = rgb(0x2457C5);
const STONE: Color = rgb(0x6B6F85);

// ---- what never moves ------------------------------------------------------------------

/// The ground, the building's floors and walls, and everything lying flat.
pub fn floor(plan: &Plan, palette: &Palette) -> Vec<Rect> {
    let mut rects = Vec::new();
    let p = palette;
    let (width, height) = (plan.width * TILE, plan.height * TILE);
    let mut pen = Pen::at(&mut rects, 0, 0);
    pen.fill(p.grass_a, 0, 0, width, height);
    for ty in 0..plan.height {
        for tx in 0..plan.width {
            let (x, y, look) = (tx * TILE, ty * TILE, hash(&format!("{ty}:{tx}")));
            if look.is_multiple_of(4) {
                let (dx, dy) = ((look % 11) as i32, ((look >> 5) % 12) as i32);
                pen.fill(p.grass_l, x + dx, y + dy, 1, 3);
                pen.fill(p.grass_l, x + dx + 2, y + dy + 1, 1, 2);
            }
            if plan.is_path((tx, ty)) {
                let odd = ty & 1;
                pen.fill(p.path_a, x, y, TILE, TILE);
                pen.fill(p.path_b, x + 1 + odd * 4, y + 1, 9, 6);
                pen.fill(p.path_b, x + 5 - odd * 2, y + 9, 10, 6);
            }
        }
    }
    let street = (plan.height - STREET) * TILE;
    pen.fill(p.walk, 0, street, width, TILE);
    for x in (0..width).step_by(24) {
        pen.fill(p.walk_lo, x, street, 1, TILE);
    }
    pen.fill(p.walk_lo, 0, street + 14, width, 2);
    pen.fill(p.road, 0, street + 16, width, 32);
    for x in (6..width).step_by(26) {
        pen.fill(p.dash, x, street + 31, 14, 1);
    }
    for ground in &plan.ground {
        lying(&mut rects, palette, *ground);
    }

    let b = plan.building;
    let (x, y, w, h) = (b.x * TILE, b.y * TILE, b.w * TILE, b.h * TILE);
    let mut pen = Pen::at(&mut rects, x, y);
    pen.fill(p.shadow, 4, h, w, 5);
    pen.fill(p.hall_a, 0, 0, w, h);
    for row in (0..b.h).step_by(2) {
        for column in (0..b.w).step_by(2) {
            if (row + column) / 2 % 2 == 1 {
                let (dx, dy) = (column * TILE, row * TILE);
                pen.fill(p.hall_b, dx, dy, (w - dx).min(32), (h - dy).min(32));
            }
        }
    }
    for room in &plan.rooms {
        room_floor(&mut rects, palette, room);
    }
    for ground in &plan.indoors {
        lying(&mut rects, palette, *ground);
    }
    let gate = b.gate * TILE - y;
    let mut pen = Pen::at(&mut rects, x, y);
    pen.fill(p.cap, 0, 0, 3, h);
    pen.fill(p.cap, w - 3, 0, 3, gate);
    pen.fill(p.cap, w - 3, gate + 32, 3, h - gate - 32);
    pen.fill(p.hall_b, w - 3, gate, 3, 32);
    rects
}

fn planks(pen: &mut Pen, p: &Palette, x: i32, y: i32, w: i32, h: i32) {
    for (row, dy) in (0..h).step_by(8).enumerate() {
        let row = row as i32;
        let color = if row % 2 == 1 { p.wood_a } else { p.wood_b };
        pen.fill(color, x, y + dy, w, (h - dy).min(8));
        for dx in (row * 23 % 48..w).step_by(48) {
            pen.fill(p.wood_l, x + dx, y + dy, 1, 7);
        }
    }
}

fn room_floor(rects: &mut Vec<Rect>, p: &Palette, room: &RoomPlan) {
    let (x, y, w, h) = (room.x * TILE, room.y * TILE, room.w * TILE, room.h * TILE);
    let mut pen = Pen::at(rects, x, y);
    let color = match room.kind {
        RoomKind::Team { color, .. } => {
            planks(&mut pen, p, 0, 32, w, h - 32);
            p.room(color)
        }
        RoomKind::Owner => {
            pen.fill(p.carpet_a, 0, 32, w, h - 32);
            p.yours()
        }
    };
    pen.fill(p.wall, 0, 0, w, 32);
    pen.fill(p.wall_lo, 0, 27, w, 5);
    pen.fill(p.cap, 0, 0, w, 3);
    pen.fill(color, 0, 3, w, 2);
    pen.fill(p.shadow, 0, 32, w, 3);
    match room.kind {
        RoomKind::Owner => {
            for left in [8, w - 30] {
                pen.fill(p.frame, left, 16, 22, 12);
                pen.fill(p.window, left + 1, 17, 20, 10);
                pen.fill(p.frame, left + 11, 17, 1, 10);
                if p.dark() {
                    pen.fill(p.star, left + 4, 19, 1, 1);
                    pen.fill(p.star, left + 16, 22, 1, 1);
                } else {
                    pen.fill(p.star, left + 3, 22, 6, 2);
                    pen.fill(p.star, left + 14, 20, 5, 2);
                }
            }
            pen.fill(color.faded(35), 12, 64, w - 24, h - 76);
            pen.fill(p.rug, 14, 66, w - 28, h - 80);
            pen.fill(p.cap, w - 3, 0, 3, 64);
            pen.fill(p.cap, w - 3, 96, 3, h - 96);
            pen.fill(p.cap_hi, w - 2, 3, 1, 60);
        }
        RoomKind::Team {
            desks_from,
            desks_across,
            lower,
            door,
            ..
        } => {
            let (left, across) = (desks_from * TILE - 8, desks_across * TILE + 16);
            if !p.dark() {
                pen.fill(WHITE.faded(50), left, 46, across, h - 60);
            }
            let tint = if p.dark() { 15 } else { 24 };
            pen.fill(color.faded(tint), left, 46, across, h - 60);
            if room.w - desks_from - desks_across >= 2 {
                shelf(&mut pen.moved(w - 26, 14), p);
            }
            let free = desks_from - if lower { 3 } else { 0 };
            if free >= 2 {
                let left = if lower { 52 } else { 6 };
                plant(&mut pen.moved(left, 38), p);
            }
            if lower {
                let left = (door - room.x) * TILE;
                planks(&mut pen, p, left, 0, 32, 34);
                pen.fill(p.cap, left - 2, 0, 2, 32);
                pen.fill(p.cap, left + 32, 0, 2, 32);
                pen.fill(p.shadow, left, 0, 32, 2);
            }
            pen.fill(p.cap, w - 3, 0, 3, h);
            pen.fill(p.cap_hi, w - 2, 3, 1, h - 3);
        }
    }
    pen.fill(p.cap, 0, 0, 3, h);
    pen.fill(p.cap_hi, 1, 3, 1, h - 3);
}

fn plant(pen: &mut Pen, p: &Palette) {
    pen.fill(p.shadow, 0, 16, 11, 3);
    pen.fill(p.pot, 2, 11, 7, 7);
    pen.fill(p.leaf_lo, 0, 3, 11, 7);
    pen.fill(p.leaf, 1, 1, 4, 7);
    pen.fill(p.leaf, 6, 0, 4, 6);
    pen.fill(p.leaf, 4, 5, 4, 6);
}

fn shelf(pen: &mut Pen, p: &Palette) {
    const BOOKS: [Color; 5] = [rgb(0xD97757), GREEN, BLUE, AMBER, rgb(0xB58AE0)];
    pen.fill(p.shadow, 0, 30, 22, 3);
    pen.fill(p.desk_lo, 0, 0, 22, 31);
    for row in 0..3 {
        pen.fill(p.cap, 2, 2 + row * 9, 18, 7);
        for (index, color) in BOOKS.into_iter().enumerate() {
            let index = index as i32;
            let gap = if row > 0 && index > 2 { 2 } else { 0 };
            let short = (index + row) % 2;
            pen.fill(
                color,
                3 + index * 3 + gap,
                3 + row * 9 + short,
                2,
                6 - short,
            );
        }
    }
}

fn flowers(pen: &mut Pen, p: &Palette, look: u32) {
    const PETALS: [Color; 5] = [PINK, YELLOW, rgb(0xF38BA8), WHITE, VIOLET];
    let color = PETALS[look as usize % PETALS.len()];
    for index in 0..3 {
        let x = ((look >> (index * 3)) % 13) as i32;
        let y = ((look >> (index * 4 + 2)) % 12) as i32;
        pen.fill(p.can_lo, x, y + 2, 1, 2);
        pen.fill(color, x - 1, y, 3, 2);
        pen.fill(AMBER, x, y, 1, 1);
    }
}

fn lying(rects: &mut Vec<Rect>, p: &Palette, ground: Ground) {
    match ground {
        Ground::Flowers { x, y, look } => flowers(&mut Pen::at(rects, x, y), p, look),
        Ground::Campfire { x, y } => {
            let mut pen = Pen::at(rects, x, y);
            pen.fill(p.sand, 22, 34, 52, 36);
            pen.fill(p.sand, 16, 40, 64, 24);
        }
        Ground::Lounge { x, y } => {
            let mut pen = Pen::at(rects, x, y);
            pen.fill(p.rug_lounge_lo, 0, 8, 124, 86);
            pen.fill(p.rug_lounge, 2, 10, 120, 82);
        }
        Ground::Courtyard { x, y } => {
            let mut pen = Pen::at(rects, x, y);
            pen.fill(p.metal_lo, -3, 3, 108, 90);
            pen.fill(p.path_b, -2, 4, 106, 88);
            pen.fill(p.grass_a, 2, 8, 98, 80);
            for index in 0..14 {
                let look = hash(&format!("c{index}"));
                let (dx, dy) = ((look % 88) as i32, ((look >> 7) % 70) as i32);
                pen.fill(p.grass_l, 5 + dx, 12 + dy, 1, 3);
            }
            pen.fill(p.sand, 54, 14, 42, 32);
            pen.fill(p.sand, 50, 20, 50, 20);
            pen.fill(p.water, 56, 16, 38, 28);
            pen.fill(p.water, 52, 22, 46, 16);
            flowers(&mut Pen::at(rects, x + 6, y + 44), p, 11);
            flowers(&mut Pen::at(rects, x + 82, y + 60), p, 7);
        }
        Ground::Games { x, y } => {
            let mut pen = Pen::at(rects, x, y);
            pen.fill(p.game_b, -4, 8, 120, 86);
            pen.fill(p.game_a, -2, 10, 116, 82);
            for index in 0..9 {
                let look = hash(&format!("s{index}"));
                let (dx, dy) = ((look % 104) as i32, ((look >> 8) % 42) as i32);
                pen.fill([PINK, MINT, YELLOW][index % 3], 4 + dx, 46 + dy, 2, 1);
            }
        }
    }
}

/// A room's wall towards the viewer, which hides feet behind it.
pub fn front_wall(pen: &mut Pen, p: &Palette, room: &RoomPlan) {
    let w = room.w * TILE;
    let mut part = |from: i32, to: i32| {
        pen.fill(p.cap, from, 0, to - from, 5);
        pen.fill(p.cap_hi, from + 1, 0, to - from - 1, 1);
    };
    match room.kind {
        RoomKind::Team {
            door, lower: false, ..
        } => {
            let door = (door - room.x) * TILE;
            part(0, door);
            part(door + 32, w);
        }
        _ => part(0, w),
    }
}

// ---- desks -----------------------------------------------------------------------------

/// What a desk's screen shows; `None` is off.
pub fn desk(pen: &mut Pen, p: &Palette, look: u32, state: Option<State>) {
    pen.fill(p.shadow, 0, 17, 33, 3);
    pen.fill(p.desk_lo, 0, 11, 32, 7);
    pen.fill(p.desk, 0, 0, 32, 12);
    pen.fill(p.desk_hi, 0, 0, 32, 1);
    pen.fill(p.desk_lo, 1, 18, 2, 3);
    pen.fill(p.desk_lo, 29, 18, 2, 3);
    pen.fill(p.metal_lo, 13, 0, 6, 3);
    pen.fill(INK, 5, -14, 22, 15);
    // Until the agent is ready, its screen stays dark.
    let on = !matches!(state, None | Some(State::Starting));
    pen.fill(if on { SCREEN } else { p.screen_off }, 6, -13, 20, 13);
    match state {
        Some(State::Asking | State::Blocked) => {
            pen.fill(AMBER, 14, -11, 4, 6);
            pen.fill(AMBER, 14, -4, 4, 2);
        }
        Some(State::Unread) => {
            for (x, y) in [(10, -7), (12, -5), (14, -7), (16, -9), (18, -11)] {
                pen.fill(SKY_BLUE, x, y, 2, 2);
            }
        }
        Some(State::Idle) => pen.fill(rgb(0x9AA3B2), 8, -11, 3, 1),
        _ => {}
    }
    if on && p.dark() {
        pen.fill(p.glow, 3, 1, 26, 6);
    }
    pen.fill(p.metal, 10, 6, 12, 3);
    pen.fill(p.metal_lo, 10, 8, 12, 1);
    if look & 1 == 1 {
        pen.fill(p.paper, 26, 3, 4, 5);
    } else {
        pen.fill(p.paper, 27, 4, 3, 4);
        pen.fill(p.metal, 30, 5, 1, 2);
    }
    if look & 2 == 2 {
        pen.fill(p.leaf, 2, 1, 3, 3);
        pen.fill(p.pot, 2, 4, 3, 3);
    } else {
        pen.fill(p.paper, 2, 3, 5, 6);
    }
}

/// Lines of code running over a working person's screen.
pub fn code(pen: &mut Pen, look: u32, tick: u32) {
    const LINES: [Color; 5] = [SKY_BLUE, MINT, AMBER, VIOLET, PALE];
    for (line, y) in [-12, -9, -7, -4, -2].into_iter().enumerate() {
        let line = line as u32;
        let number = (tick.wrapping_add(line).wrapping_add(look)) % 97;
        let width = 4 + (number * 7 + look % 11) % 11;
        let indent = number * 3 % 4;
        let shown = if line == 4 { 1 + tick % width } else { width };
        let color = LINES[(number + look % 5) as usize % LINES.len()];
        pen.fill(color, 7 + indent as i32, y, shown as i32, 1);
    }
}

pub fn chair(pen: &mut Pen, p: &Palette) {
    pen.fill(INK, 9, 19, 14, 10);
    pen.fill(p.chair, 10, 20, 12, 8);
    pen.fill(p.chair_hi, 10, 20, 12, 2);
    pen.fill(INK, 15, 29, 2, 3);
    pen.fill(INK, 11, 31, 10, 1);
}

/// A background agent, bobbing.
pub fn robot(pen: &mut Pen, p: &Palette, up: bool) {
    let lift = -i32::from(up);
    pen.fill(p.shadow, 0, 9, 9, 2);
    pen.fill(INK, 0, 1 + lift, 9, 8);
    pen.fill(rgb(0xDCE3F0), 1, 2 + lift, 7, 6);
    pen.fill(INK, 2, 4 + lift, 5, 2);
    pen.fill(MINT, 3, 4 + lift, 1, 1);
    pen.fill(MINT, 5, 4 + lift, 1, 1);
    pen.fill(AMBER, 4, lift - 1, 1, 2);
}

/// Background commands, blinking.
pub fn server(pen: &mut Pen, p: &Palette, tick: u32) {
    pen.fill(p.shadow, 0, 13, 10, 2);
    pen.fill(INK, 0, 0, 10, 14);
    pen.fill(p.metal_lo, 1, 1, 8, 12);
    for row in 0..3 {
        let on = tick + row;
        let y = 2 + row as i32 * 4;
        pen.fill(INK, 2, y, 6, 2);
        let color = if on.is_multiple_of(3) { AMBER } else { LEAF };
        pen.fill(color, 3 + (on % 2) as i32 * 2, y, 1, 1);
    }
}

// ---- signs over people -------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sign {
    Question,
    Blocked,
    Envelope,
    /// An agy plan waiting for review.
    Plan,
}

pub fn sign(pen: &mut Pen, sign: Sign) {
    let paper = match sign {
        Sign::Question | Sign::Blocked => rgb(0xFFC246),
        Sign::Envelope => WHITE,
        Sign::Plan => rgb(0xE4D9FF),
    };
    pen.fill(INK, 1, 0, 11, 11);
    pen.fill(INK, 0, 1, 13, 9);
    pen.fill(INK, 5, 11, 3, 2);
    pen.fill(paper, 1, 1, 11, 9);
    pen.fill(paper, 6, 10, 1, 2);
    match sign {
        Sign::Question => {
            pen.fill(INK, 4, 2, 5, 1);
            pen.fill(INK, 8, 3, 1, 2);
            pen.fill(INK, 6, 5, 2, 1);
            pen.fill(INK, 6, 6, 1, 1);
            pen.fill(INK, 6, 8, 1, 1);
        }
        Sign::Blocked => {
            pen.fill(INK, 6, 2, 2, 4);
            pen.fill(INK, 6, 7, 2, 2);
        }
        Sign::Envelope => {
            pen.fill(DEEP_BLUE, 2, 3, 9, 6);
            pen.fill(WHITE, 3, 4, 7, 4);
            for (x, y, w) in [(3, 4, 1), (9, 4, 1), (4, 5, 1), (8, 5, 1), (5, 6, 3)] {
                pen.fill(DEEP_BLUE, x, y, w, 1);
            }
        }
        Sign::Plan => {
            let violet = rgb(0x6B3FC4);
            pen.fill(violet, 3, 2, 7, 7);
            pen.fill(WHITE, 4, 3, 5, 5);
            pen.fill(AMBER, 5, 1, 3, 2);
            for y in [4, 6] {
                pen.fill(violet, 5, y, 3, 1);
            }
        }
    }
}

/// What two idle people talk about.
pub fn talk(pen: &mut Pen, topic: u32, tick: u32) {
    pen.fill(INK, 1, 0, 13, 10);
    pen.fill(INK, 0, 1, 15, 8);
    pen.fill(INK, 5, 10, 3, 2);
    pen.fill(WHITE, 1, 1, 13, 8);
    pen.fill(WHITE, 6, 9, 1, 2);
    match topic {
        // A heart.
        3 => {
            for (x, y, w, h) in [
                (4, 2, 3, 2),
                (8, 2, 3, 2),
                (4, 3, 7, 2),
                (5, 5, 5, 1),
                (6, 6, 3, 1),
                (7, 7, 1, 1),
            ] {
                pen.fill(RED, x, y, w, h);
            }
        }
        // Music.
        4 => {
            for (x, y, w, h) in [
                (6, 2, 1, 5),
                (6, 2, 5, 1),
                (10, 2, 1, 4),
                (4, 6, 3, 2),
                (8, 5, 3, 2),
            ] {
                pen.fill(BLUE, x, y, w, h);
            }
        }
        // A smile.
        2 => {
            for (x, y, w, h) in [(4, 2, 2, 2), (9, 2, 2, 2), (4, 5, 7, 1), (5, 6, 5, 1)] {
                pen.fill(INK, x, y, w, h);
            }
        }
        // Words.
        _ => {
            for dot in 0..3 {
                let y = if tick % 4 == dot { 3 } else { 4 };
                pen.fill(INK, 3 + dot as i32 * 4, y, 2, 2);
            }
        }
    }
}

// ---- furniture in the shared areas ---------------------------------------------------------

pub fn owner_desk(pen: &mut Pen, p: &Palette, owner: &Person) {
    pen.fill(INK, 23, -20, 18, 24);
    pen.fill(rgb(0x8C3F4C), 24, -19, 16, 22);
    for rect in &owner.bust {
        pen.fill(rect.color, 24 + rect.x, rect.y - 15, rect.w, rect.h);
    }
    pen.fill(p.shadow, 0, 17, 65, 3);
    pen.fill(p.desk_lo, 0, 8, 64, 10);
    pen.fill(p.desk_hi, 0, 2, 64, 7);
    pen.fill(p.yours(), 28, 11, 8, 3);
    pen.fill(p.paper, 8, 3, 8, 5);
    pen.fill(p.metal_lo, 46, -3, 11, 8);
    pen.fill(p.metal, 47, -2, 9, 6);
}

pub fn sofa(pen: &mut Pen, p: &Palette) {
    pen.fill(p.shadow, 0, 19, 81, 3);
    pen.fill(p.sofa_lo, 0, -2, 80, 21);
    pen.fill(p.sofa, 2, -4, 76, 14);
    pen.fill(p.sofa_hi, 2, -4, 76, 2);
    pen.fill(p.sofa_lo, 39, -2, 1, 18);
    pen.fill(p.sofa_hi, 5, 9, 70, 5);
    pen.fill(p.sofa, 0, 2, 6, 16);
    pen.fill(p.sofa, 74, 2, 6, 16);
    pen.fill(p.sofa_hi, 0, 2, 6, 2);
    pen.fill(p.sofa_hi, 74, 2, 6, 2);
    pen.fill(AMBER, 8, 2, 8, 7);
    pen.fill(rgb(0x6FD3BD), 64, 2, 8, 7);
}

pub fn coffee_table(pen: &mut Pen, p: &Palette) {
    pen.fill(p.shadow, 1, 13, 20, 3);
    pen.fill(p.metal_lo, 10, 4, 2, 10);
    pen.fill(p.desk_lo, 0, 1, 22, 4);
    pen.fill(p.desk_hi, 0, 0, 22, 3);
    pen.fill(p.paper, 4, -2, 3, 3);
    pen.fill(p.paper, 14, -2, 3, 3);
}

pub fn coffee_bar(pen: &mut Pen, p: &Palette, tick: u32) {
    pen.fill(p.shadow, 0, 24, 33, 3);
    pen.fill(p.desk_lo, 0, 10, 32, 15);
    pen.fill(p.desk_hi, 0, 6, 32, 5);
    pen.fill(p.metal_lo, 3, -7, 13, 14);
    pen.fill(p.metal, 4, -6, 11, 5);
    pen.fill(RED, 6, -4, 2, 2);
    pen.fill(p.paper, 7, 3, 4, 4);
    pen.fill(p.paper, 20, 3, 4, 4);
    pen.fill(p.paper, 25, 3, 4, 4);
    let steam = (tick / 2 % 4) as i32;
    pen.fill(rgba(0xE6EBF5, 153), 8 + steam % 2, 1 - steam, 1, 2);
}

/// Ripples and the duck; the water itself is on the ground.
pub fn pond(pen: &mut Pen, p: &Palette, tick: u32) {
    let t = (tick % 7920) as i32;
    pen.fill(p.water_hi, 58 + t % 22, 22, 6 - (t % 16) / 4, 1);
    pen.fill(p.water_hi, 66 + (t + 9) % 20, 38, 5, 1);
    let swum = t / 2 % 36;
    let back = swum >= 18;
    let x = if back { 36 - swum } else { swum };
    pen.fill(WHITE, 62 + x, 30, 8, 4);
    pen.fill(WHITE, if back { 60 } else { 68 } + x, 26, 4, 5);
    pen.fill(AMBER, if back { 58 } else { 72 } + x, 28, 2, 1);
    pen.fill(INK, if back { 61 } else { 70 } + x, 27, 1, 1);
}

pub fn bench(pen: &mut Pen, p: &Palette) {
    pen.fill(p.shadow, 0, 19, 77, 3);
    pen.fill(INK, 4, 6, 3, 15);
    pen.fill(INK, 69, 6, 3, 15);
    pen.fill(p.desk_lo, 0, 0, 76, 3);
    pen.fill(p.desk_hi, 0, 4, 76, 3);
    pen.fill(p.desk, 0, 11, 76, 5);
}

pub fn arcade(pen: &mut Pen, p: &Palette, second: bool, tick: u32) {
    pen.fill(p.shadow, 0, 34, 24, 3);
    pen.fill(INK, 0, 0, 24, 35);
    pen.fill(if second { GREEN } else { RED }, 1, 1, 22, 33);
    pen.fill(INK, 3, 8, 18, 13);
    pen.fill(SCREEN, 4, 9, 16, 11);
    pen.fill(YELLOW, 3, 2, 18, 4);
    pen.fill(INK, 2, 22, 20, 5);
    pen.fill(AMBER, 5, 23, 2, 2);
    pen.fill(SKY_BLUE, 15, 23, 2, 2);
    pen.fill(MINT, 18, 23, 2, 2);
    let ball = ((tick + if second { 7 } else { 0 }) % 22) as i32;
    if second {
        pen.fill(MINT, 5 + ball.min(22 - ball), 17, 4, 1);
        pen.fill(AMBER, 6 + ball * 3 % 12, 10 + ball % 6, 1, 1);
        for brick in 0..4 {
            pen.fill(VIOLET, 5 + brick * 4, 10, 3, 1);
        }
    } else {
        for enemy in 0..3 {
            pen.fill(LEAF, 5 + enemy * 5 + ball / 4 % 3, 11, 3, 2);
        }
        pen.fill(PALE, 5 + ball % 13, 18, 3, 1);
        pen.fill(AMBER, 6 + ball % 13, 17 - ball % 7, 1, 1);
    }
}

/// The ball flies while both players are there.
pub fn tennis_table(pen: &mut Pen, p: &Palette, playing: Option<u32>) {
    pen.fill(p.shadow, 0, 14, 50, 3);
    pen.fill(INK, 3, 10, 2, 6);
    pen.fill(INK, 43, 10, 2, 6);
    pen.fill(rgb(0x1F6F5C), 0, -3, 48, 14);
    pen.fill(GREEN, 1, -2, 46, 11);
    pen.fill(WHITE, 1, 3, 46, 1);
    pen.fill(PALE, 23, -7, 2, 14);
    match playing {
        Some(step) => {
            const HEIGHTS: [i32; 9] = [0, 3, 6, 7, 8, 7, 6, 3, 0];
            let over = (step % 16) as i32;
            let over = over.min(16 - over);
            pen.fill(WHITE, 4 + over * 38 / 8, -2 - HEIGHTS[over as usize], 2, 2);
        }
        None => pen.fill(WHITE, 30, 1, 2, 2),
    }
}

// ---- outside ---------------------------------------------------------------------------------

pub fn tree(pen: &mut Pen, p: &Palette, look: u32) {
    let taller = (look % 3) as i32;
    pen.fill(p.shadow, -9, -2, 18, 4);
    pen.fill(p.trunk, -2, -8, 4, 8);
    if look % 7 < 2 {
        for tier in 0..4 {
            pen.fill(p.can_lo, -3 - tier * 2, -29 + tier * 6, 6 + tier * 4, 7);
            pen.fill(p.can, -2 - tier * 2, -29 + tier * 6, 4 + tier * 4, 5);
        }
        return;
    }
    let (leaf, light, shade) = if look.is_multiple_of(11) {
        (rgb(0xC98BB0), rgb(0xE3AFCB), rgb(0xA06A8C))
    } else {
        (p.can, p.can_hi, p.can_lo)
    };
    pen.fill(shade, -10, -22, 20, 14);
    pen.fill(shade, -7, -26 - taller, 14, 20 + taller);
    pen.fill(leaf, -9, -22, 17, 11);
    pen.fill(leaf, -6, -25 - taller, 12, 15 + taller);
    pen.fill(light, -6, -22 - taller, 6, 5);
    pen.fill(light, 1, -18, 4, 3);
    if look % 11 == 5 {
        pen.fill(RED, -5, -14, 2, 2);
        pen.fill(RED, 4, -12, 2, 2);
    }
}

pub fn lamp(pen: &mut Pen, p: &Palette) {
    pen.fill(p.shadow, -2, 0, 6, 2);
    pen.fill(INK, 0, -28, 2, 29);
    pen.fill(INK, -3, -31, 8, 4);
    pen.fill(CREAM, -2, -28, 6, 2);
}

pub fn fire(pen: &mut Pen, p: &Palette, tick: u32) {
    let k = (tick % 3) as i32;
    let wide = i32::from(k == 1);
    pen.fill(p.shadow, -2, 12, 24, 4);
    pen.fill(STONE, -1, 11, 22, 4);
    pen.fill(p.trunk, 1, 9, 18, 3);
    pen.fill(RED, 5 - wide, k, 10 + wide, 10 - k);
    pen.fill(AMBER, 6, 2 + k, 8, 8 - k);
    pen.fill(CREAM, 8, 5, 4, 5);
    pen.fill(AMBER, 9 + k * 2, -4 - k * 2, 1, 1);
}

pub fn log(pen: &mut Pen, p: &Palette) {
    pen.fill(p.trunk, 0, 2, 36, 8);
    pen.fill(p.desk_hi, 0, 2, 36, 2);
}

/// Someone at home: a lit window in the apartment building.
pub struct Resident<'a> {
    pub id: &'a str,
    pub agent: hq_signals::event::Agent,
    pub away: bool,
    pub chosen: bool,
}

/// How tall the apartment building is for this many people, in art pixels, and its rows of
/// windows. It never grows past the top of the scene.
pub fn apartments_height(residents: usize, foot: i32) -> (i32, i32) {
    let rows = (residents as i32 + WINDOWS_ACROSS - 1) / WINDOWS_ACROSS;
    let rows = rows.clamp(3, ((foot - 45) / 11).max(3));
    (rows, rows * 11 + 25)
}

/// A window's place from the building's top left.
pub fn window(index: usize) -> (i32, i32) {
    let index = index as i32;
    (
        4 + index % WINDOWS_ACROSS * 11,
        7 + index / WINDOWS_ACROSS * 11,
    )
}

/// The building with its foot at `y`; `pen` is at its top left.
pub fn apartments(
    pen: &mut Pen,
    p: &Palette,
    wardrobe: &mut Wardrobe,
    residents: &[Resident],
    (rows, h): (i32, i32),
) {
    pen.fill(p.shadow, 3, h - 2, 84, 6);
    pen.fill(INK, 0, 0, 83, h);
    pen.fill(p.home, 1, 3, 81, h - 4);
    pen.fill(p.home_lo, 1, h - 19, 81, 18);
    pen.fill(p.roof, -2, -3, 87, 7);
    pen.fill(p.roof_hi, -2, -3, 87, 2);
    pen.fill(p.metal_lo, 64, -12, 8, 9);
    pen.fill(p.metal, 65, -11, 6, 3);
    pen.fill(INK, 14, -13, 1, 10);
    pen.fill(INK, 11, -13, 7, 1);
    for index in 0..(rows * WINDOWS_ACROSS) as usize {
        let (x, y) = window(index);
        let resident = residents.get(index);
        if resident.is_some_and(|resident| resident.chosen) {
            pen.fill(WHITE, x - 1, y - 1, 11, 11);
        }
        pen.fill(INK, x, y, 9, 9);
        let Some(resident) = resident else {
            pen.fill(p.window, x + 1, y + 1, 7, 7);
            pen.fill(p.star, x + 2, y + 2, 2, 1);
            continue;
        };
        let person = wardrobe.person(resident.id, Dress::Agent(resident.agent));
        let mut inside = Vec::new();
        let mut room = Pen::at(&mut inside, 0, 0);
        room.fill(rgb(0xFFD98A), 1, 1, 7, 7);
        glimpse(&mut room, person, 0, 0);
        if hash(resident.id).is_multiple_of(3) {
            room.fill(RED, 1, 1, 1, 7);
        }
        for rect in inside {
            let color = if resident.away {
                rect.color.greyed()
            } else {
                rect.color
            };
            pen.fill(color, x + rect.x, y + rect.y, rect.w, rect.h);
        }
    }
    pen.fill(INK, 33, h - 17, 17, 17);
    pen.fill(p.desk_lo, 34, h - 16, 15, 16);
    pen.fill(p.desk_hi, 35, h - 15, 6, 15);
    pen.fill(p.desk_hi, 42, h - 15, 6, 15);
    pen.fill(AMBER, 40, h - 8, 1, 1);
    pen.fill(AMBER, 42, h - 8, 1, 1);
    pen.fill(RED, 30, h - 20, 23, 3);
    pen.fill(WHITE, 34, h - 20, 4, 3);
    pen.fill(WHITE, 42, h - 20, 4, 3);
    for x in [6, 58] {
        pen.fill(p.can_lo, x, h - 6, 20, 6);
        pen.fill(p.can, x + 1, h - 7, 18, 4);
    }
}

/// Rings of light around a lamp at night.
pub fn glow(pen: &mut Pen, light: Light) {
    let color = if light.warm {
        rgba(0xFF963C, 15)
    } else {
        rgba(0xFFD68C, 18)
    };
    for ring in 0..5 {
        let radius = f64::from(light.radius) * (1. - f64::from(ring) * 0.18);
        let mut y = -radius;
        while y < radius {
            let half = ((radius * radius - y * y).sqrt() / 2.).round() as i32 * 2;
            pen.fill(color, -half, y.round() as i32, half * 2, 2);
            y += 2.;
        }
    }
}

// ---- animals and cars --------------------------------------------------------------------------

pub fn critter(rects: &mut Vec<Rect>, p: &Palette, critter: &Critter, plan: &Plan, tick: u32) {
    let blink = tick % 2 == 1;
    let (x, y) = (critter.x.round() as i32, critter.y.round() as i32);
    match critter.kind {
        Kind::Car {
            leftward,
            color,
            bus,
        } => {
            let lane = if leftward { 1 } else { 2 };
            let mut shape = Vec::new();
            let width = if bus { 46 } else { 28 };
            car(&mut Pen::at(&mut shape, 0, 0), p, color, bus, width);
            let y = (plan.height - lane) * TILE + 1;
            Pen::at(rects, x, y).stamp(&shape, width, leftward);
        }
        Kind::Vacuum => {
            let mut pen = Pen::at(rects, x - 6, y - 5);
            pen.fill(p.shadow, 0, 5, 13, 3);
            pen.fill(INK, 0, 0, 12, 6);
            pen.fill(rgb(0xDCE3F0), 1, 0, 10, 4);
            let light = if blink && critter.walking() {
                LEAF
            } else {
                GREEN
            };
            pen.fill(light, 5, 1, 2, 2);
        }
        Kind::Cat | Kind::Dog => {
            let mut shape = Vec::new();
            animal(
                &mut Pen::at(&mut shape, 0, 0),
                p,
                critter.kind == Kind::Cat,
                critter.walking(),
                blink,
            );
            Pen::at(rects, x - 8, y - 10).stamp(&shape, 16, critter.leftward);
        }
    }
}

fn car(pen: &mut Pen, p: &Palette, color: usize, bus: bool, width: i32) {
    const PAINT: [Color; CAR_COLORS] = [RED, BLUE, AMBER, GREEN, PALE];
    let top = if bus { -10 } else { -3 };
    pen.fill(p.shadow, 0, 12, width, 3);
    pen.fill(INK, 0, top, width, 14 - top);
    let paint = if bus { AMBER } else { PAINT[color] };
    pen.fill(paint, 1, top + 1, width - 2, 11 - top);
    if bus {
        for index in 0..5 {
            pen.fill(GLASS, 4 + index * 8, -7, 6, 7);
        }
    } else {
        pen.fill(GLASS, 9, -1, 5, 5);
        pen.fill(GLASS, 16, -1, 5, 5);
    }
    for x in [4, width - 10] {
        pen.fill(INK, x, 9, 6, 6);
        pen.fill(rgb(0x8A92A8), x + 2, 11, 2, 2);
    }
    pen.fill(CREAM, width - 2, 6, 2, 3);
    pen.fill(RED, 0, 6, 2, 3);
    if p.dark() {
        pen.fill(rgba(0xFFE3A3, 41), width, 2, 26, 9);
    }
}

fn animal(pen: &mut Pen, p: &Palette, cat: bool, walking: bool, blink: bool) {
    let (fur, patch) = if cat {
        (rgb(0xE39A4E), rgb(0xC47A32))
    } else {
        (rgb(0xB98D6E), rgb(0x7A5642))
    };
    let wag = i32::from(!blink);
    pen.fill(p.shadow, 1, 10, 14, 2);
    if cat && !walking {
        pen.fill(INK, 4, 0, 9, 11);
        pen.fill(fur, 5, 2, 7, 8);
        pen.fill(INK, 4, -2, 2, 3);
        pen.fill(INK, 11, -2, 2, 3);
        pen.fill(patch, 5, 6, 7, 1);
        pen.fill(INK, 7, 4, 1, 1);
        pen.fill(INK, 10, 4, 1, 1);
        pen.fill(fur, 1, 8, 4, 2);
        pen.fill(fur, wag, 6, 1, 3);
        return;
    }
    pen.fill(INK, 1, 3, 12, 6);
    pen.fill(fur, 2, 4, 10, 4);
    pen.fill(patch, 5, 4, 2, 3);
    pen.fill(INK, 9, -1, 7, 7);
    pen.fill(fur, 10, 0, 5, 5);
    pen.fill(INK, 13, 2, 1, 1);
    if cat {
        pen.fill(INK, 9, -3, 2, 3);
        pen.fill(INK, 14, -3, 2, 3);
    } else {
        pen.fill(patch, 9, 0, 2, 4);
    }
    pen.fill(patch, 0, if walking { 1 } else { wag }, 2, 4);
    let step = i32::from(walking && blink);
    pen.fill(INK, 3 - step, 8, 2, 3);
    pen.fill(INK, 10 + step, 8, 2, 3);
}

/// Fireflies at night, butterflies and a flock of birds by day.
pub fn sky(rects: &mut Vec<Rect>, p: &Palette, plan: &Plan, step: u32) {
    let (width, height) = ((plan.width * TILE) as u32, (plan.height * TILE) as u32);
    let ground = ((plan.height - STREET) * TILE) as u32;
    let time = step as f32;
    // Around a fixed place outside, never over the building.
    let drifting = |name: &str, index: u32, slow: (f32, f32), reach: (f32, f32)| {
        let place = hash(&format!("{name}{index}"));
        let turn = index as f32;
        let x = (place % width) as f32 + (time / slow.0 + turn).sin() * reach.0;
        let y = ((place >> 8) % ground) as f32 + (time / slow.1 + turn * 2.).cos() * reach.1;
        let (x, y) = (x as i32, y as i32);
        let tile = (x.div_euclid(TILE), y.div_euclid(TILE));
        plan.is_outside(tile).then_some((x, y))
    };
    if p.dark() {
        for index in 0..9 {
            let lit = (time / 9. + index as f32 * 1.7).sin() > -0.2;
            if let Some((x, y)) = drifting("fly", index, (40., 33.), (14., 10.)).filter(|_| lit) {
                let mut pen = Pen::at(rects, x, y);
                pen.fill(rgba(0xE9F59A, 71), -1, -1, 3, 3);
                pen.fill(rgb(0xE9F59A), 0, 0, 1, 1);
            }
        }
        return;
    }
    const WINGS: [Color; 4] = [rgb(0xF38BA8), AMBER, SKY_BLUE, VIOLET];
    for index in 0..4 {
        if let Some((x, y)) = drifting("bug", index, (30., 21.), (22., 12.)) {
            let mut pen = Pen::at(rects, x, y);
            let open = step / 2 % 2 == 1;
            let (left, w) = if open { (-2, 2) } else { (-1, 1) };
            pen.fill(WINGS[index as usize], left, 0, w, 2);
            pen.fill(WINGS[index as usize], 1, 0, w, 2);
            pen.fill(INK, 0, 0, 1, 2);
        }
    }
    let flown = (step % 420) as i32;
    for (index, (behind, below)) in [(0, 0), (14, -9), (16, 8), (30, -16)]
        .into_iter()
        .enumerate()
    {
        let x = flown * 4 - 40 - behind;
        let y = height as i32 * 28 / 100 + below - flown / 4;
        let mut pen = Pen::at(rects, x, y);
        let flap = if (step as usize + index) % 6 < 3 {
            -2
        } else {
            0
        };
        pen.fill(rgba(0x28283C, 41), 0, 34, 6, 2);
        pen.fill(WHITE, -3, flap, 3, 2);
        pen.fill(WHITE, 3, flap, 3, 2);
        pen.fill(rgb(0x5B6278), -1, 0, 5, 2);
    }
}
