//! Drawing the office's artwork (add-office-view D6). Everything is made of plain
//! rectangles in art pixels. A finished item is turned into a picture once, enlarged to
//! whole device pixels, and found again by its contents, so a kept picture is never stale.

use std::hash::{DefaultHasher, Hash, Hasher};

/// Red, green, blue and opacity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Color(pub [u8; 4]);

pub const fn rgb(hex: u32) -> Color {
    rgba(hex, 255)
}

pub const fn rgba(hex: u32, opacity: u8) -> Color {
    Color([(hex >> 16) as u8, (hex >> 8) as u8, hex as u8, opacity])
}

impl Color {
    /// The same colour at `percent` of its opacity.
    pub fn faded(self, percent: u32) -> Color {
        let Color([r, g, b, a]) = self;
        Color([r, g, b, (u32::from(a) * percent / 100) as u8])
    }

    /// The greyed look of people whose computer cannot be reached.
    pub fn greyed(self) -> Color {
        let Color([r, g, b, a]) = self;
        let light = (u32::from(r) * 3 + u32::from(g) * 6 + u32::from(b)) / 10;
        // Towards mid grey, so dark outlines and white details both step back.
        let grey = ((light + 128) / 2) as u8;
        Color([grey, grey, grey, a])
    }
}

/// A filled rectangle in art pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub color: Color,
}

/// Adds rectangles relative to a place.
pub struct Pen<'a> {
    rects: &'a mut Vec<Rect>,
    x: i32,
    y: i32,
}

impl<'a> Pen<'a> {
    pub fn at(rects: &'a mut Vec<Rect>, x: i32, y: i32) -> Pen<'a> {
        Pen { rects, x, y }
    }

    /// A pen for a part of the same thing, `x` and `y` further.
    pub fn moved(&mut self, x: i32, y: i32) -> Pen<'_> {
        Pen {
            x: self.x + x,
            y: self.y + y,
            rects: self.rects,
        }
    }

    pub fn fill(&mut self, color: Color, x: i32, y: i32, w: i32, h: i32) {
        if w > 0 && h > 0 {
            self.rects.push(Rect {
                x: self.x + x,
                y: self.y + y,
                w,
                h,
                color,
            });
        }
    }

    /// A shape drawn for a width of `width`, turned to face the other way when `mirrored`.
    pub fn stamp(&mut self, shape: &[Rect], width: i32, mirrored: bool) {
        for rect in shape {
            let x = if mirrored {
                width - rect.x - rect.w
            } else {
                rect.x
            };
            self.fill(rect.color, x, rect.y, rect.w, rect.h);
        }
    }
}

/// Something drawn in the scene; what stands lower on the screen is drawn later.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub depth: i32,
    pub rects: Vec<Rect>,
}

/// The area `rects` cover, as left, top, width and height.
pub fn extent(rects: &[Rect]) -> Option<(i32, i32, i32, i32)> {
    let left = rects.iter().map(|r| r.x).min()?;
    let top = rects.iter().map(|r| r.y).min()?;
    let right = rects.iter().map(|r| r.x + r.w).max()?;
    let bottom = rects.iter().map(|r| r.y + r.h).max()?;
    Some((left, top, right - left, bottom - top))
}

/// A key for what `rects` look like, wherever they are.
pub fn look(rects: &[Rect], left: i32, top: i32) -> u64 {
    let mut hasher = DefaultHasher::new();
    for rect in rects {
        (rect.x - left, rect.y - top, rect.w, rect.h, rect.color).hash(&mut hasher);
    }
    hasher.finish()
}

/// Pixels of `rects` within an area, row by row, with unmultiplied opacity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    pub width: i32,
    pub height: i32,
    pub pixels: Vec<[u8; 4]>,
}

impl Picture {
    pub fn of(rects: &[Rect], left: i32, top: i32, width: i32, height: i32) -> Picture {
        let mut picture = Picture {
            width,
            height,
            pixels: vec![[0; 4]; (width * height) as usize],
        };
        picture.draw(rects, left, top);
        picture
    }

    pub fn draw(&mut self, rects: &[Rect], left: i32, top: i32) {
        for rect in rects {
            let across = (rect.x - left).max(0)..(rect.x - left + rect.w).min(self.width);
            for y in (rect.y - top).max(0)..(rect.y - top + rect.h).min(self.height) {
                for x in across.clone() {
                    let under = &mut self.pixels[(y * self.width + x) as usize];
                    *under = over(rect.color, *under);
                }
            }
        }
    }

    /// Each pixel repeated `by` times both ways, in the blue-green-red order GPUI takes.
    /// Only the part `columns` by `rows` of the picture is taken.
    pub fn enlarged(
        &self,
        columns: std::ops::Range<i32>,
        rows: std::ops::Range<i32>,
        by: i32,
    ) -> Vec<u8> {
        let by = by as usize;
        let line = columns.len() * by * 4;
        let mut out = Vec::with_capacity(line * rows.len() * by);
        for y in rows {
            let start = out.len();
            for x in columns.clone() {
                let [r, g, b, a] = self.pixels[(y * self.width + x) as usize];
                for _ in 0..by {
                    out.extend_from_slice(&[b, g, r, a]);
                }
            }
            for _ in 1..by {
                out.extend_from_within(start..start + line);
            }
        }
        out
    }
}

/// `top` painted over `under`.
fn over(top: Color, under: [u8; 4]) -> [u8; 4] {
    let Color([r, g, b, a]) = top;
    if a == 255 || under[3] == 0 {
        return top.0;
    }
    let a = u32::from(a);
    let below = u32::from(under[3]) * (255 - a) / 255;
    let total = a + below;
    if total == 0 {
        return under;
    }
    let mix = |t: u8, u: u8| {
        ((u32::from(t) * a + u32::from(u) * below + total / 2) / total).min(255) as u8
    };
    [
        mix(r, under[0]),
        mix(g, under[1]),
        mix(b, under[2]),
        total.min(255) as u8,
    ]
}

/// A steady number for a text, so looks and scattered details stay the same.
pub fn hash(text: &str) -> u32 {
    text.chars().fold(2_166_136_261, |hash, letter| {
        (hash ^ letter as u32).wrapping_mul(16_777_619)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: Color = rgb(0xFF0000);

    fn rect(x: i32, y: i32, color: Color) -> Rect {
        Rect {
            x,
            y,
            w: 2,
            h: 1,
            color,
        }
    }

    #[test]
    fn a_look_is_the_same_anywhere_and_differs_with_its_contents() {
        let here = [rect(0, 0, RED), rect(1, 3, RED)];
        let there = [rect(40, 20, RED), rect(41, 23, RED)];
        let other = [rect(40, 20, RED), rect(41, 23, rgb(0x00FF00))];
        assert_eq!(look(&here, 0, 0), look(&there, 40, 20));
        assert_ne!(look(&here, 0, 0), look(&other, 40, 20));
        assert_eq!(extent(&there), Some((40, 20, 3, 4)));
        assert_eq!(extent(&[]), None);
    }

    #[test]
    fn every_art_pixel_becomes_a_whole_square() {
        let picture = Picture::of(&[rect(1, 0, rgb(0x102030))], 0, 0, 3, 2);
        let out = picture.enlarged(0..3, 0..2, 2);
        assert_eq!(out.len(), 6 * 4 * 4);
        let pixel = |x: usize, y: usize| &out[(y * 6 + x) * 4..][..4];
        for (x, y) in [(2, 0), (5, 1), (3, 1)] {
            assert_eq!(pixel(x, y), [0x30, 0x20, 0x10, 255], "at {x},{y}");
        }
        for (x, y) in [(1, 0), (2, 2)] {
            assert_eq!(pixel(x, y), [0; 4], "at {x},{y}");
        }
    }

    #[test]
    fn see_through_colours_mix_with_what_is_under_them() {
        assert_eq!(over(rgba(0, 128), [255, 255, 255, 255])[0], 127);
        assert_eq!(over(rgba(0x112233, 40), [0; 4]), [0x11, 0x22, 0x33, 40]);
    }
}
