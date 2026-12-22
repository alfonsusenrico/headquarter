//! The people's looks (add-office-view D6): 16 by 24 art pixels, drawn from pixel maps.
//! Skin, hair and hair length come from the session's id, so a session stays the same
//! person; headwear and clothes tell the agent.

use std::collections::HashMap;

use hq_signals::event::Agent;

use super::palette::{INK, RED, WHITE};
use super::pen::{Color, Pen, Rect, hash, rgb};

pub const WIDTH: i32 = 16;
const HEIGHT: i32 = 24;

/// Half rows, mirrored: columns 0 to 7. `o` outline, `h` hair, `s` skin, `d` and `k` shaded
/// skin, `e` eyes, `c` clothes, `C` shaded clothes.
const FRONT: [&str; 19] = [
    "........", ".....ooo", "...oohhh", "..ohhhhh", "..ohhhhh", ".ohhhhhh", ".ohhhhhh", ".ohhsshh",
    ".ohsssss", ".ohssess", ".ohssess", "..okssss", "...ossss", "...oocss", "..occccc", "..ococcc",
    "..ococcc", "..osoccc", "...oocCC",
];
const BACK: [&str; 19] = [
    "........", ".....ooo", "...oohhh", "..ohhhhh", "..ohhhhh", ".ohhhhhh", ".ohhhhhh", ".ohhhhhh",
    ".ohhhhhh", ".ohhhhhh", ".ohhhhhh", "..ohhhhh", "...odhhh", "...oocCC", "..occccc", "..ococcc",
    "..ococcc", "..osoccc", "...oocCC",
];
/// Facing right, whole rows.
const SIDE: [&str; 19] = [
    "................",
    ".....oooooo.....",
    "...oohhhhhhoo...",
    "..ohhhhhhhhhho..",
    "..ohhhhhhhhhho..",
    ".ohhhhhhhhhhhho.",
    ".ohhhhhhhhhhhho.",
    ".ohhhhhhhhssso..",
    ".ohhhhhsssssso..",
    ".ohhhhssssseso..",
    ".ohhhhssssseso..",
    "..ohhhsssskso...",
    "...oodssssoo....",
    "....oocccoo.....",
    "....occcccco....",
    "....occoccco....",
    "....occoccco....",
    "....occsccco....",
    "....oocccco.....",
];

const SKIN: [(Color, Color); 5] = [
    (rgb(0xF3C9A5), rgb(0xD79F7A)),
    (rgb(0xE0A878), rgb(0xBC8055)),
    (rgb(0xB97B52), rgb(0x925B3A)),
    (rgb(0x8A5636), rgb(0x683E26)),
    (rgb(0xFADCC4), rgb(0xE0B091)),
];
const HAIR: [Color; 7] = [
    rgb(0x3A2B2A),
    rgb(0x6B432C),
    rgb(0xB0713A),
    rgb(0x26293A),
    rgb(0x8C3F2F),
    rgb(0xD8B26A),
    rgb(0x5A5F73),
];
const TROUSERS: Color = rgb(0x3F4A66);
const SHOES: Color = rgb(0x2A2635);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum View {
    Front,
    Back,
    Side,
}

/// Who a person is dressed as.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Dress {
    Agent(Agent),
    /// The owner, behind the desk in "Your office".
    Owner,
}

struct Clothes {
    cloth: Color,
    shaded: Color,
    /// Headwear, and its lighter part.
    head: Color,
    light: Color,
}

impl Dress {
    fn clothes(self) -> Clothes {
        let (cloth, shaded, head, light) = match self {
            Dress::Agent(Agent::Claude) => (0xD97757, 0xB25A3D, 0xC9623F, 0xF0A184),
            Dress::Agent(Agent::Codex) => (0xE4E7EE, 0xB4BACA, 0x2F9E86, 0x6FD3BD),
            Dress::Agent(Agent::Agy) => (0x5B84E8, 0x3F62BD, 0x3C62C9, 0x8FB0FF),
            Dress::Owner => (0x3E4663, 0x2B3149, 0x2B3149, 0x3E4663),
        };
        Clothes {
            cloth: rgb(cloth),
            shaded: rgb(shaded),
            head: rgb(head),
            light: rgb(light),
        }
    }
}

/// One person, drawn from every side.
#[derive(Debug, Clone)]
pub struct Person {
    /// Head and shoulders, from the front and from behind.
    pub bust: Vec<Rect>,
    pub back: Vec<Rect>,
    /// Standing, then two steps of walking.
    pub front: [Vec<Rect>; 3],
    pub behind: [Vec<Rect>; 3],
    /// Facing right.
    pub side: [Vec<Rect>; 3],
    pub skin: Color,
    pub cloth: Color,
    pub shaded: Color,
    pub head: Color,
    pub trousers: Color,
    pub shoes: Color,
}

struct Canvas([Option<Color>; (WIDTH * HEIGHT) as usize]);

impl Canvas {
    fn new() -> Canvas {
        Canvas([None; (WIDTH * HEIGHT) as usize])
    }

    fn dot(&mut self, color: Color, x: i32, y: i32, w: i32, h: i32) {
        for row in y.max(0)..(y + h).min(HEIGHT) {
            for column in x.max(0)..(x + w).min(WIDTH) {
                self.0[(row * WIDTH + column) as usize] = Some(color);
            }
        }
    }

    /// Runs of one colour as rectangles.
    fn rects(&self) -> Vec<Rect> {
        let mut rects: Vec<Rect> = Vec::new();
        for (index, color) in self.0.iter().enumerate() {
            let (x, y) = (index as i32 % WIDTH, index as i32 / WIDTH);
            let Some(color) = *color else {
                continue;
            };
            match rects.last_mut() {
                Some(last) if last.y == y && last.color == color && last.x + last.w == x => {
                    last.w += 1;
                }
                _ => rects.push(Rect {
                    x,
                    y,
                    w: 1,
                    h: 1,
                    color,
                }),
            }
        }
        rects
    }
}

impl Person {
    pub fn new(id: &str, dress: Dress) -> Person {
        let look = hash(id);
        let (skin, _) = SKIN[look as usize % SKIN.len()];
        let clothes = dress.clothes();
        let views = [View::Front, View::Back, View::Side];
        let [front, back, side] = views.map(|view| body(look, dress, view));
        let steps = |body: &Canvas, side: bool| [0, 1, 2].map(|step| with_legs(body, step, side));
        Person {
            front: steps(&front, false),
            behind: steps(&back, false),
            side: steps(&side, true),
            bust: front.rects(),
            back: back.rects(),
            skin,
            cloth: clothes.cloth,
            shaded: clothes.shaded,
            head: clothes.head,
            trousers: TROUSERS,
            shoes: SHOES,
        }
    }
}

fn body(look: u32, dress: Dress, view: View) -> Canvas {
    let (skin, shade) = SKIN[look as usize % SKIN.len()];
    let hair = HAIR[(look >> 4) as usize % HAIR.len()];
    let long_hair = (look >> 9).is_multiple_of(3);
    let clothes = dress.clothes();
    let (head, light) = (clothes.head, clothes.light);
    let mut canvas = Canvas::new();
    let rows = match view {
        View::Front => FRONT,
        View::Back => BACK,
        View::Side => SIDE,
    };
    for (y, row) in rows.iter().enumerate() {
        let mirrored = row.chars().rev();
        for (x, letter) in row.chars().chain(mirrored).take(WIDTH as usize).enumerate() {
            let color = match letter {
                'o' | 'e' => INK,
                'h' => hair,
                's' => skin,
                'd' | 'k' => shade,
                'c' => clothes.cloth,
                'C' => clothes.shaded,
                _ => continue,
            };
            canvas.dot(color, x as i32, y as i32, 1, 1);
        }
    }
    if long_hair {
        if view == View::Side {
            canvas.dot(hair, 2, 11, 4, 3);
        } else {
            canvas.dot(hair, 1, 11, 2, 3);
            canvas.dot(hair, 13, 11, 2, 3);
        }
        if view == View::Back {
            canvas.dot(hair, 3, 11, 10, 4);
        }
    }
    match dress {
        // A knitted hat.
        Dress::Agent(Agent::Claude) => {
            canvas.dot(light, 7, 0, 2, 1);
            canvas.dot(head, 5, 1, 6, 1);
            canvas.dot(head, 4, 2, 8, 1);
            canvas.dot(head, 3, 3, 10, 2);
            canvas.dot(light, 2, 5, 12, 2);
            canvas.dot(light, 5, 2, 2, 1);
            for x in (3..13).step_by(2) {
                canvas.dot(head, x, 6, 1, 1);
            }
        }
        // Headphones.
        Dress::Agent(Agent::Codex) => {
            canvas.dot(head, 4, 1, 8, 1);
            canvas.dot(head, 3, 2, 2, 1);
            canvas.dot(head, 11, 2, 2, 1);
            if view == View::Side {
                canvas.dot(head, 6, 2, 2, 5);
                canvas.dot(head, 5, 7, 4, 4);
                canvas.dot(light, 6, 8, 2, 2);
            } else {
                canvas.dot(head, 1, 3, 2, 4);
                canvas.dot(head, 13, 3, 2, 4);
                canvas.dot(head, 0, 7, 2, 4);
                canvas.dot(head, 14, 7, 2, 4);
                canvas.dot(light, 0, 8, 1, 2);
                canvas.dot(light, 15, 8, 1, 2);
            }
        }
        // A cap.
        Dress::Agent(Agent::Agy) => {
            canvas.dot(head, 5, 1, 6, 1);
            canvas.dot(head, 4, 2, 8, 1);
            canvas.dot(head, 3, 3, 10, 2);
            canvas.dot(head, 2, 5, 12, 1);
            canvas.dot(light, 6, 2, 2, 1);
            match view {
                View::Front => canvas.dot(light, 3, 5, 10, 2),
                View::Side => canvas.dot(light, 10, 5, 6, 2),
                View::Back => canvas.dot(hair, 6, 4, 4, 2),
            }
        }
        Dress::Owner if view == View::Front => {
            canvas.dot(WHITE, 7, 13, 2, 2);
            canvas.dot(RED, 7, 15, 2, 3);
        }
        Dress::Owner => {}
    }
    canvas
}

/// The body over a pair of legs: standing (0) or in one of two steps.
fn with_legs(body: &Canvas, step: usize, side: bool) -> Vec<Rect> {
    let mut canvas = Canvas::new();
    let mut leg = |x: i32, length: i32| {
        canvas.dot(INK, x - 1, 18, 5, length + 1);
        canvas.dot(TROUSERS, x, 18, 3, length - 2);
        canvas.dot(SHOES, x, 16 + length, 3, 2);
    };
    match (side, step) {
        (true, 0) => leg(6, 5),
        (true, 1) => {
            leg(3, 4);
            leg(8, 5);
        }
        (true, _) => {
            leg(7, 4);
            leg(5, 5);
        }
        (false, _) => {
            leg(4, if step == 1 { 3 } else { 5 });
            leg(9, if step == 2 { 3 } else { 5 });
        }
    }
    for (under, over) in canvas.0.iter_mut().zip(&body.0) {
        *under = over.or(*under);
    }
    canvas.rects()
}

/// Everyone's looks, made once.
#[derive(Default)]
pub struct Wardrobe(HashMap<(String, Dress), Person>);

impl Wardrobe {
    pub fn person(&mut self, id: &str, dress: Dress) -> &Person {
        self.0
            .entry((id.to_owned(), dress))
            .or_insert_with(|| Person::new(id, dress))
    }
}

/// The skin, headwear and clothes seen through a window at home.
pub fn glimpse(pen: &mut Pen, person: &Person, x: i32, y: i32) {
    pen.fill(person.head, x + 3, y + 3, 3, 2);
    pen.fill(person.skin, x + 3, y + 5, 3, 1);
    pen.fill(person.cloth, x + 2, y + 6, 5, 2);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_is_always_the_same_person_and_agents_differ() {
        let of = |id: &str, agent| Person::new(id, Dress::Agent(agent)).front[0].clone();
        assert_eq!(of("one", Agent::Claude), of("one", Agent::Claude));
        assert_ne!(of("one", Agent::Claude), of("one", Agent::Codex));
        assert_ne!(of("one", Agent::Codex), of("one", Agent::Agy));
        let looks: std::collections::HashSet<_> = (0..40)
            .map(|index| of(&format!("s{index}"), Agent::Claude))
            .collect();
        assert!(looks.len() > 15, "{} looks", looks.len());
    }

    #[test]
    fn people_stay_within_their_frame() {
        for agent in Agent::ALL {
            let person = Person::new("one", Dress::Agent(agent));
            let shapes = person
                .front
                .iter()
                .chain(&person.behind)
                .chain(&person.side);
            for rect in shapes.flatten() {
                assert!(rect.x >= 0 && rect.x + rect.w <= WIDTH);
                assert!(rect.y >= 0 && rect.y + rect.h <= HEIGHT);
            }
        }
    }
}
