//! Pictures of the artwork on the graphics card (add-office-view D6). GPUI smooths any
//! image it stretches, so each one is enlarged to whole device pixels first and drawn one
//! to one. A picture not drawn for a while is released.

use std::collections::HashMap;
use std::sync::Arc;

use gpui::{Bounds, Corners, Pixels, RenderImage, Window, fill, point, px, size};

use super::pen::{Color, Picture, Rect, extent, look};

/// Frames a picture is kept without being drawn: about 5 seconds.
const KEPT_FOR: u32 = 60;
/// The floor is cut into tiles at most this large, in device pixels, which every graphics
/// card takes.
const LARGEST: i32 = 1024;

struct Kept {
    image: Arc<RenderImage>,
    drawn: u32,
}

/// Where the scene is in the window: its upper left corner and the pixels per art pixel,
/// in device pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct View {
    pub left: i32,
    pub top: i32,
    pub scale: i32,
    /// The display's scale factor.
    pub factor: f32,
}

impl View {
    /// An area in art pixels, as the window measures it.
    pub fn area(&self, x: i32, y: i32, w: i32, h: i32) -> Bounds<Pixels> {
        let at = |value: i32| px(value as f32 / self.factor);
        Bounds::new(
            point(
                at(self.left + x * self.scale),
                at(self.top + y * self.scale),
            ),
            size(at(w * self.scale), at(h * self.scale)),
        )
    }
}

pub fn paint_color(Color([r, g, b, a]): Color) -> gpui::Hsla {
    let share = |part: u8| f32::from(part) / 255.;
    gpui::Rgba {
        r: share(r),
        g: share(g),
        b: share(b),
        a: share(a),
    }
    .into()
}

#[derive(Default)]
pub struct Pictures {
    kept: HashMap<u64, Kept>,
    floor: Vec<(Rect, Arc<RenderImage>)>,
    /// Replaced pictures, released at the next frame.
    old: Vec<Arc<RenderImage>>,
    scale: i32,
    frame: u32,
    /// Said once per office when GPUI refuses a picture.
    failed: bool,
}

impl Pictures {
    /// Starts a frame: pictures of another scale, and those not drawn lately, are released.
    pub fn begin(&mut self, scale: i32, window: &mut Window) {
        self.frame = self.frame.wrapping_add(1);
        if self.scale != scale {
            self.forget();
            self.scale = scale;
        }
        let frame = self.frame;
        let old = &mut self.old;
        self.kept.retain(|_, kept| {
            let recent = frame.wrapping_sub(kept.drawn) <= KEPT_FOR;
            if !recent {
                old.push(kept.image.clone());
            }
            recent
        });
        self.release_old(window);
    }

    /// Everything is drawn anew, as after a change of theme, building or scale.
    pub fn forget(&mut self) {
        self.old
            .extend(self.kept.drain().map(|(_, kept)| kept.image));
        self.old
            .extend(self.floor.drain(..).map(|(_, image)| image));
    }

    fn release_old(&mut self, window: &mut Window) {
        for image in self.old.drain(..) {
            if let Err(error) = window.drop_image(image) {
                log::warn!("office: a picture was not released: {error:#}");
            }
        }
    }

    /// Frees the graphics card's memory; the office closes.
    pub fn release(&mut self, window: &mut Window) {
        self.forget();
        self.release_old(window);
    }

    /// How many pictures the graphics card holds.
    #[cfg(test)]
    pub fn held(&self) -> usize {
        self.kept.len() + self.floor.len()
    }

    pub fn has_floor(&self) -> bool {
        !self.floor.is_empty()
    }

    pub fn set_floor(&mut self, rects: &[Rect], width: i32, height: i32) {
        let picture = Picture::of(rects, 0, 0, width, height);
        let tile = (LARGEST / self.scale.max(1)).max(1);
        for y in (0..height).step_by(tile as usize) {
            for x in (0..width).step_by(tile as usize) {
                let (w, h) = (tile.min(width - x), tile.min(height - y));
                let pixels = picture.enlarged(x..x + w, y..y + h, self.scale);
                if let Some(image) = image(pixels, w * self.scale, h * self.scale) {
                    let place = Rect {
                        x,
                        y,
                        w,
                        h,
                        color: Color([0; 4]),
                    };
                    self.floor.push((place, image));
                }
            }
        }
    }

    pub fn draw_floor(&mut self, view: View, window: &mut Window) {
        for (place, image) in std::mem::take(&mut self.floor) {
            let area = view.area(place.x, place.y, place.w, place.h);
            self.paint(area, image.clone(), window);
            self.floor.push((place, image));
        }
    }

    pub fn draw(&mut self, rects: &[Rect], view: View, window: &mut Window) {
        // One plain rectangle needs no picture.
        if let [rect] = rects {
            let area = view.area(rect.x, rect.y, rect.w, rect.h);
            window.paint_quad(fill(area, paint_color(rect.color)));
            return;
        }
        let Some((left, top, w, h)) = extent(rects) else {
            return;
        };
        let area = view.area(left, top, w, h);
        if !area.intersects(&window.content_mask().bounds) {
            return;
        }
        let key = look(rects, left, top);
        let known = self.kept.get_mut(&key).map(|kept| {
            kept.drawn = self.frame;
            kept.image.clone()
        });
        let image = known.or_else(|| {
            let picture = Picture::of(rects, left, top, w, h);
            let pixels = picture.enlarged(0..w, 0..h, view.scale);
            let image = image(pixels, w * view.scale, h * view.scale)?;
            let kept = Kept {
                image: image.clone(),
                drawn: self.frame,
            };
            self.kept.insert(key, kept);
            Some(image)
        });
        if let Some(image) = image {
            self.paint(area, image, window);
        }
    }

    fn paint(&mut self, area: Bounds<Pixels>, image: Arc<RenderImage>, window: &mut Window) {
        let painted = window.paint_image(area, area, Corners::default(), image, 0, false);
        if let Err(error) = painted
            && !self.failed
        {
            self.failed = true;
            log::warn!("office: a picture was not drawn: {error:#}");
        }
    }
}

fn image(pixels: Vec<u8>, width: i32, height: i32) -> Option<Arc<RenderImage>> {
    let buffer = image::RgbaImage::from_raw(width as u32, height as u32, pixels)?;
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(buffer)])))
}
