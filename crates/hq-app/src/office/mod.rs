//! The office view: every session as a person in a small pixel-art office
//! (`openspec/changes/add-office-view/design.md`). `cast` says who is there, `plan`,
//! `route` and `seating` where they are, `scene` and `art` what that looks like, and this
//! file draws it and takes the pointer and the keyboard. Nothing here is stored or logged.

mod art;
mod cast;
mod critters;
mod palette;
mod pen;
mod people;
mod pictures;
mod plan;
mod route;
mod scene;
mod seating;

use std::collections::HashMap;

use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, App, Bounds, Context, CursorStyle, EventEmitter, FocusHandle, Focusable, Font,
    FontWeight, InteractiveElement, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ParentElement, Pixels, Point, Render, ShapedLine, SharedString,
    StatefulInteractiveElement, Styled, Task, TextAlign, TextRun, Window, canvas, div, point, px,
    quad, size,
};
use hq_protocol::sidebar;
use hq_signals::event::NeedsReason;

pub use cast::Cast;
use cast::{Member, State};
use palette::Palette;
use pen::{Color, rgb};
use people::Wardrobe;
use pictures::{Pictures, View, paint_color};
use plan::{Facing, Frame, TILE};
use scene::{Label, LabelKind};
use seating::World;

use crate::sidebar::model::MOTION_STEP;
use crate::terminal::view::hsla;
use crate::theme::{Chrome, Theme};

/// How far the pointer moves before a press becomes a drag.
const DRAG_FROM: f32 = 4.;
const CARD_WIDTH: f32 = 240.;
/// Shortened names kept between frames; more are forgotten and shaped again.
const LINES_KEPT: usize = 400;
/// Room for the phone mark before a name.
const PHONE_WIDTH: f32 = 9.;

/// What the office asks of the window around it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OfficeEvent {
    /// Open this session.
    Open(String),
    /// Back to what the pane showed before.
    Leave,
    /// Everyone moved a step. The sidebar's motion follows it, so both share a frame.
    Stepped(u64),
}

struct Drag {
    from: Point<Pixels>,
    camera: (i32, i32),
    moved: bool,
}

pub struct OfficeView {
    world: World,
    palette: Palette,
    chrome: Chrome,
    wardrobe: Wardrobe,
    pictures: Pictures,
    lines: HashMap<LineKey, ShapedLine>,
    /// Chosen with the arrow keys, or the session the pane showed.
    chosen: Option<String>,
    pointed: Option<String>,
    drag: Option<Drag>,
    /// Where the scene's corner is in the pane, in device pixels.
    camera: (i32, i32),
    /// The pane, as last laid out.
    pane: Bounds<Pixels>,
    /// Whether the window can be seen; hidden, nothing moves.
    visible: bool,
    motion: Option<Task<()>>,
    focus: FocusHandle,
}

impl EventEmitter<OfficeEvent> for OfficeView {}

impl Focusable for OfficeView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl OfficeView {
    /// `still` when the system asks for reduced motion.
    pub fn new(
        cast: Cast,
        theme: &Theme,
        still: bool,
        visible: bool,
        shown: Option<&str>,
        cx: &mut Context<Self>,
    ) -> OfficeView {
        // The pane's real size is known at the first layout.
        let frame = Frame {
            width: 1200,
            height: 800,
            factor: 1.,
        };
        let seed = seating::seed(&cast, hq_signals::now_ms());
        OfficeView {
            chosen: shown.map(str::to_owned),
            world: World::new(cast, frame, still, seed),
            palette: Palette::of(theme),
            chrome: theme.chrome,
            wardrobe: Wardrobe::default(),
            pictures: Pictures::default(),
            lines: HashMap::new(),
            pointed: None,
            drag: None,
            camera: (0, 0),
            pane: Bounds::default(),
            visible,
            motion: None,
            focus: cx.focus_handle(),
        }
    }

    /// Follows the sessions, the theme and the reduced motion setting.
    pub fn follow(&mut self, cast: Cast, theme: &Theme, still: bool, cx: &mut Context<Self>) {
        let palette = Palette::of(theme);
        if self.palette != palette {
            self.palette = palette;
            self.pictures.forget();
            self.lines.clear();
            cx.notify();
        }
        if self.chrome != theme.chrome {
            self.chrome = theme.chrome;
            cx.notify();
        }
        if self.world.still != still {
            self.world.still = still;
            self.world.place_everyone();
            cx.notify();
        }
        if self.world.cast != cast {
            let before = self.world.plan.rooms.clone();
            let size = self.scene_size();
            self.world.update(cast);
            if self.world.plan.rooms != before {
                self.pictures.forget();
            }
            if self.scene_size() != size {
                self.camera = self.fitted_camera();
            }
            let gone = |id: &Option<String>| {
                id.as_deref()
                    .is_some_and(|id| self.world.cast.member(id).is_none())
            };
            let (chosen, pointed) = (gone(&self.chosen), gone(&self.pointed));
            if chosen {
                self.chosen = None;
            }
            if pointed {
                self.pointed = None;
            }
            cx.notify();
        }
    }

    /// The window was hidden or shown again. Nothing moves while hidden, so afterwards
    /// everyone is put where they belong.
    pub fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        if self.visible == visible {
            return;
        }
        self.visible = visible;
        if visible {
            self.world.place_everyone();
            cx.notify();
        } else {
            self.motion = None;
        }
    }

    /// Frees the pictures; the office closes.
    pub fn release(&mut self, window: &mut Window) {
        self.motion = None;
        self.pictures.release(window);
    }

    /// 12 steps a second while the office is on screen (add-office-view D7). The task ends
    /// with the view.
    fn keep_moving(&mut self, cx: &mut Context<Self>) {
        if self.world.still || !self.visible {
            self.motion = None;
            return;
        }
        if self.motion.is_some() {
            return;
        }
        self.motion = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(MOTION_STEP).await;
                let moved = this.update(cx, |office, cx| {
                    office.world.advance();
                    cx.emit(OfficeEvent::Stepped(u64::from(office.world.step)));
                    cx.notify();
                });
                if moved.is_err() {
                    break;
                }
            }
        }));
    }

    // ---- the view ---------------------------------------------------------------------

    /// The scene's size in device pixels.
    fn scene_size(&self) -> (i32, i32) {
        let plan = &self.world.plan;
        let tile = TILE * plan.scale;
        (plan.width * tile, plan.height * tile)
    }

    /// The upper left corner when the scene is centred, or starts at the corner when much
    /// of it does not fit.
    fn fitted_camera(&self) -> (i32, i32) {
        let frame = self.world.frame();
        let (width, height) = self.scene_size();
        let place = |pane: i32, scene: i32| {
            let over = pane - scene;
            if over < -scene / 10 {
                0
            } else {
                over.min(0) / 2
            }
        };
        (place(frame.width, width), place(frame.height, height))
    }

    fn move_camera(&mut self, (x, y): (i32, i32)) {
        let frame = self.world.frame();
        let (width, height) = self.scene_size();
        let within = |at: i32, pane: i32, scene: i32| at.clamp((pane - scene).min(0), 0);
        self.camera = (
            within(x, frame.width, width),
            within(y, frame.height, height),
        );
    }

    /// Fits the scene to the pane when its size or the display changed.
    fn lay_out(&mut self, pane: Bounds<Pixels>, factor: f32) {
        self.pane = pane;
        let device = |value: Pixels| (f32::from(value) * factor).round() as i32;
        let frame = Frame {
            width: device(pane.size.width),
            height: device(pane.size.height),
            factor,
        };
        if frame.width <= 0 || frame.height <= 0 || frame == self.world.frame() {
            return;
        }
        let zoom = self.world.zoom();
        self.world.fit(frame, zoom);
        self.pictures.forget();
        self.lines.clear();
        self.camera = self.fitted_camera();
    }

    fn zoom_to(&mut self, zoom: i32, cx: &mut Context<Self>) {
        let frame = self.world.frame();
        let scale = self.world.plan.scale as f32;
        let middle = |pane: i32, camera: i32| (pane as f32 / 2. - camera as f32) / scale;
        let (x, y) = (
            middle(frame.width, self.camera.0),
            middle(frame.height, self.camera.1),
        );
        self.world.fit(frame, zoom);
        self.pictures.forget();
        self.lines.clear();
        if zoom == 0 {
            self.camera = self.fitted_camera();
        } else {
            let scale = self.world.plan.scale as f32;
            let corner = |pane: i32, at: f32| (pane as f32 / 2. - at * scale).round() as i32;
            self.move_camera((corner(frame.width, x), corner(frame.height, y)));
        }
        cx.notify();
    }

    fn zoom_out(&mut self, cx: &mut Context<Self>) {
        if self.world.plan.scale > 1 {
            self.zoom_to(self.world.zoom() - 1, cx);
        }
    }

    /// A place in the window, in art pixels.
    fn to_scene(&self, at: Point<Pixels>) -> (f32, f32) {
        let factor = self.world.frame().factor;
        let scale = self.world.plan.scale as f32;
        let along = |at: Pixels, from: Pixels, camera: i32| {
            (f32::from(at - from) * factor - camera as f32) / scale
        };
        (
            along(at.x, self.pane.origin.x, self.camera.0),
            along(at.y, self.pane.origin.y, self.camera.1),
        )
    }

    fn session_at(&self, at: Point<Pixels>) -> Option<String> {
        let (x, y) = self.to_scene(at);
        scene::at(&self.world, x, y).map(str::to_owned)
    }

    // ---- pointer and keyboard -----------------------------------------------------------

    fn pressed(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        self.drag = Some(Drag {
            from: event.position,
            camera: self.camera,
            moved: false,
        });
    }

    fn pointer_moved(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        // A release outside the pane is not reported; the button tells.
        if event.pressed_button != Some(MouseButton::Left) {
            self.drag = None;
        }
        let factor = self.world.frame().factor;
        if let Some(drag) = &mut self.drag {
            let (dx, dy) = (
                f32::from(event.position.x - drag.from.x),
                f32::from(event.position.y - drag.from.y),
            );
            drag.moved |= dx.hypot(dy) > DRAG_FROM;
            if drag.moved {
                let to = (
                    drag.camera.0 + (dx * factor).round() as i32,
                    drag.camera.1 + (dy * factor).round() as i32,
                );
                self.pointed = None;
                self.move_camera(to);
                cx.notify();
            }
            return;
        }
        let pointed = self.session_at(event.position);
        if self.pointed != pointed {
            self.pointed = pointed;
            cx.notify();
        }
    }

    fn released(&mut self, event: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        let clicked = self.drag.take().is_some_and(|drag| !drag.moved);
        if clicked && let Some(id) = self.session_at(event.position) {
            cx.emit(OfficeEvent::Open(id));
        }
    }

    fn key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.modifiers.modified() {
            return;
        }
        let facing = match event.keystroke.key.as_str() {
            "up" => Facing::Up,
            "down" => Facing::Down,
            "left" => Facing::Left,
            "right" => Facing::Right,
            "enter" => {
                if let Some(id) = self.chosen.clone() {
                    cx.emit(OfficeEvent::Open(id));
                }
                cx.stop_propagation();
                return;
            }
            "escape" => {
                cx.emit(OfficeEvent::Leave);
                cx.stop_propagation();
                return;
            }
            _ => return,
        };
        if let Some(next) = scene::next(&self.world, self.chosen.as_deref(), facing) {
            self.chosen = Some(next.to_owned());
            self.pointed = None;
            self.show_chosen();
            cx.notify();
        }
        cx.stop_propagation();
    }

    /// Moves the view so the chosen person is in it.
    fn show_chosen(&mut self) {
        let frame = self.world.frame();
        let scale = self.world.plan.scale;
        let chosen = self.chosen.as_deref();
        let place = scene::places(&self.world)
            .into_iter()
            .find(|(id, ..)| chosen == Some(*id));
        let Some((_, x, y)) = place else {
            return;
        };
        let margin = 2 * TILE * scale;
        let into_view = |camera: i32, at: f32, pane: i32| {
            let shown = camera + (at * scale as f32) as i32;
            if shown < margin {
                camera + margin - shown
            } else if shown > pane - margin {
                camera - (shown - (pane - margin))
            } else {
                camera
            }
        };
        self.move_camera((
            into_view(self.camera.0, x, frame.width),
            into_view(self.camera.1, y, frame.height),
        ));
    }

    // ---- drawing --------------------------------------------------------------------------

    fn paint(&mut self, pane: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        let view = self.paint_scene(pane, window);
        let chosen = [self.chosen.as_deref(), self.pointed.as_deref()];
        for label in scene::labels(&self.world, &chosen) {
            self.paint_label(&label, view, window, cx);
        }
    }

    /// Everything but the names.
    fn paint_scene(&mut self, pane: Bounds<Pixels>, window: &mut Window) -> View {
        let factor = window.scale_factor();
        let device = |value: Pixels| (f32::from(value) * factor).round() as i32;
        let view = View {
            left: device(pane.origin.x) + self.camera.0,
            top: device(pane.origin.y) + self.camera.1,
            scale: self.world.plan.scale,
            factor,
        };
        self.pictures.begin(view.scale, window);
        if !self.pictures.has_floor() {
            let plan = &self.world.plan;
            let rects = art::floor(plan, &self.palette);
            let (width, height) = (plan.width * TILE, plan.height * TILE);
            self.pictures.set_floor(&rects, width, height);
        }
        self.pictures.draw_floor(view, window);
        let chosen = self.pointed.as_deref().or(self.chosen.as_deref());
        let items = scene::items(&self.world, &self.palette, &mut self.wardrobe, chosen);
        for item in items {
            self.pictures.draw(&item.rects, view, window);
        }
        view
    }

    fn paint_label(&mut self, label: &Label, view: View, window: &mut Window, cx: &mut App) {
        let scale = view.scale as f32 / view.factor;
        let text_size = (5.4 * scale).clamp(10., 13.);
        let at = point(
            px((view.left as f32 + label.x * view.scale as f32) / view.factor),
            px((view.top as f32 + label.y * view.scale as f32) / view.factor),
        );
        let widest = label.widest as f32 * scale;
        let colors = LabelColors::of(&self.palette);
        if label.kind == LabelKind::Room {
            let line_height = px(text_size + 5.);
            let top = at.y - line_height / 2.;
            let name = self.line(
                &label.text,
                "",
                text_size + 1.,
                widest,
                true,
                colors.text,
                window,
            );
            let count = self.line(
                &label.after,
                "",
                text_size + 1.,
                widest,
                true,
                colors.count,
                window,
            );
            let after = at.x + name.width() + px(6.);
            draw_line(&name, point(at.x, top), line_height, window, cx);
            draw_line(&count, point(after, top), line_height, window, cx);
            return;
        }
        let (text, back) = if label.kind == LabelKind::Chosen {
            (colors.chosen, colors.text)
        } else {
            (colors.text, self.palette.label)
        };
        let phone = if label.phone { PHONE_WIDTH } else { 0. };
        let line = self.line(
            &label.text,
            &label.after,
            text_size,
            widest - phone,
            false,
            text,
            window,
        );
        let height = px(text_size + 5.);
        let width = line.width() + px(8. + phone);
        // A name at the edge of the pane stays readable; one beyond it is not shown.
        if !self.pane.contains(&at) {
            return;
        }
        let left = (at.x - width / 2.)
            .min(self.pane.right() - width - px(3.))
            .max(self.pane.left() + px(3.));
        let tag = Bounds::new(point(left, at.y - height / 2.), size(width, height));
        window.paint_quad(gpui::fill(tag, paint_color(back)).corner_radii(px(4.)));
        if label.phone {
            let mark = Bounds::new(point(left + px(4.), at.y - px(4.5)), size(px(6.), px(9.)));
            window.paint_quad(quad(
                mark,
                px(1.5),
                gpui::transparent_black(),
                px(1.),
                paint_color(text),
                gpui::BorderStyle::default(),
            ));
        }
        let origin = point(left + px(4. + phone), tag.top());
        draw_line(&line, origin, height, window, cx);
    }

    /// `text` shortened to fit `widest`, with `after` always whole.
    #[allow(clippy::too_many_arguments)]
    fn line(
        &mut self,
        text: &str,
        after: &str,
        text_size: f32,
        widest: f32,
        strong: bool,
        color: Color,
        window: &mut Window,
    ) -> ShapedLine {
        let key = LineKey {
            text: text.to_owned(),
            after: after.to_owned(),
            widest: widest.round() as i32,
            strong,
            color,
        };
        if let Some(line) = self.lines.get(&key) {
            return line.clone();
        }
        if self.lines.len() >= LINES_KEPT {
            self.lines.clear();
        }
        let font = Font {
            weight: if strong {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::MEDIUM
            },
            ..window.text_style().font()
        };
        let shape = |text: String| {
            // The text system takes one line only.
            let text: SharedString = text.replace(['\n', '\r'], " ").into();
            let run = TextRun {
                len: text.len(),
                font: font.clone(),
                color: paint_color(color),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            window
                .text_system()
                .shape_line(text, px(text_size), &[run], None)
        };
        let mut line = shape(format!("{text}{after}"));
        let mut kept: Vec<char> = text.chars().collect();
        while line.width() > px(widest) && kept.len() > 1 {
            kept.pop();
            let shortened: String = kept.iter().collect();
            line = shape(format!("{}…{after}", shortened.trim_end()));
        }
        self.lines.insert(key, line.clone());
        line
    }

    fn render_card(&self) -> Option<AnyElement> {
        let member = self.world.cast.member(self.pointed.as_deref()?)?;
        let (_, x, y) = scene::places(&self.world)
            .into_iter()
            .find(|(id, ..)| *id == member.id)?;
        let factor = self.world.frame().factor;
        let scale = self.world.plan.scale as f32;
        let at = |place: f32, camera: i32| (camera as f32 + place * scale) / factor;
        let (x, y) = (at(x, self.camera.0), at(y, self.camera.1));
        let gap = 14. * scale / factor;
        let (width, height) = (
            f32::from(self.pane.size.width),
            f32::from(self.pane.size.height),
        );
        let lines = card_lines(&self.world.cast, member, hq_signals::now_ms());
        let tall = 40. + lines.len() as f32 * 19.;
        // Beside the person, on the side with room for it.
        let left = if x + gap + CARD_WIDTH > width - 8. {
            x - gap - CARD_WIDTH
        } else {
            x + gap
        };
        let chrome = self.chrome;
        Some(
            div()
                .absolute()
                .left(px(left.max(8.)))
                .top(px((y - 40.).min(height - tall - 8.).max(8.)))
                .w(px(CARD_WIDTH))
                .p(px(10.))
                .flex()
                .flex_col()
                .gap(px(2.))
                .rounded(px(8.))
                .border_1()
                .border_color(hsla(chrome.track))
                .bg(hsla(chrome.sidebar).opacity(1.))
                .text_size(px(12.5))
                .text_color(hsla(chrome.muted))
                .child(
                    div()
                        .text_size(px(13.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(hsla(chrome.text))
                        .truncate()
                        .child(member.name.clone()),
                )
                .children(lines.into_iter().map(|line| div().truncate().child(line)))
                .into_any_element(),
        )
    }

    fn render_zoom(&self, cx: &mut Context<Self>) -> AnyElement {
        let chrome = self.chrome;
        let button = |id: &'static str, label: &'static str| {
            div()
                .id(id)
                .h(px(26.))
                .min_w(px(26.))
                .px(px(7.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(6.))
                .cursor_pointer()
                .hover(move |style| style.bg(hsla(chrome.selected)))
                .child(label)
        };
        div()
            .absolute()
            // The home building and the campfire are on the right.
            .left(px(10.))
            .bottom(px(10.))
            .occlude()
            .flex()
            .gap(px(2.))
            .p(px(2.))
            .rounded(px(8.))
            .border_1()
            .border_color(hsla(chrome.track))
            .bg(hsla(chrome.sidebar).opacity(1.))
            .text_size(px(12.5))
            .text_color(hsla(chrome.text))
            .child(
                button("office-out", "−").on_click(cx.listener(|this, _, _, cx| {
                    this.zoom_out(cx);
                })),
            )
            .child(
                button("office-fit", "Fit").on_click(cx.listener(|this, _, _, cx| {
                    this.zoom_to(0, cx);
                })),
            )
            .child(
                button("office-in", "+").on_click(cx.listener(|this, _, _, cx| {
                    this.zoom_to(this.world.zoom() + 1, cx);
                })),
            )
            .into_any_element()
    }
}

/// The lines under the name on a card.
fn card_lines(cast: &Cast, member: &Member, now_ms: u64) -> Vec<String> {
    let room = cast
        .rooms
        .iter()
        .find(|room| room.id == member.room)
        .map_or("Ungrouped", |room| room.name.as_str());
    let mut lines = vec![format!("{} · {room}", member.agent.display_name())];
    let state = match member.state {
        State::Working => "working",
        State::Asking | State::Blocked => match member.reason {
            Some(NeedsReason::Question) => "needs you: question",
            Some(NeedsReason::Permission) => "needs you: permission",
            Some(NeedsReason::Auth) => "needs you: sign in",
            _ => "needs you",
        },
        State::Unread => "idle, not read yet",
        State::Idle => "idle",
        State::Inactive => "inactive",
        State::Starting => "starting",
        State::Elsewhere => "running in another terminal",
    };
    lines.push(
        if matches!(member.state, State::Working | State::Starting) {
            state.to_owned()
        } else {
            let age = sidebar::age(now_ms.saturating_sub(member.last_activity_at));
            format!("{state} · {age}")
        },
    );
    if member.review {
        lines.push("plan to review".to_owned());
    }
    lines.extend(member.background.clone());
    if let Some(phone) = &member.phone {
        lines.push(format!("open on {phone}"));
    }
    if let Some(host) = &member.host {
        let reach = if member.away {
            ", cannot be reached"
        } else {
            ""
        };
        lines.push(format!("on {host}{reach}"));
    }
    lines
}

struct LabelColors {
    text: Color,
    count: Color,
    /// On a tag filled with `text`.
    chosen: Color,
}

impl LabelColors {
    fn of(palette: &Palette) -> LabelColors {
        let dark = palette.dark();
        LabelColors {
            text: palette.ink,
            count: if dark { rgb(0xC9CEDA) } else { palette.dim },
            chosen: if dark { rgb(0x171A21) } else { rgb(0xFFFFFF) },
        }
    }
}

#[derive(PartialEq, Eq, Hash)]
struct LineKey {
    text: String,
    after: String,
    widest: i32,
    strong: bool,
    color: Color,
}

fn draw_line(
    line: &ShapedLine,
    at: Point<Pixels>,
    height: Pixels,
    window: &mut Window,
    cx: &mut App,
) {
    // A line without its glyphs is a font problem GPUI has already reported.
    let _ = line.paint(at, height, TextAlign::Left, None, window, cx);
}

impl Render for OfficeView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.keep_moving(cx);
        let (layout, painter) = (cx.entity(), cx.entity());
        let empty = self.world.cast.members.is_empty();
        let hint = if crate::shortcuts::MAC {
            "Nobody is in yet. Press ⌘N to start a session."
        } else {
            "Nobody is in yet. Press Ctrl+Shift+N to start a session."
        };
        let chrome = self.chrome;
        div()
            .id("office")
            .track_focus(&self.focus)
            .size_full()
            .relative()
            .overflow_hidden()
            .bg(paint_color(self.palette.grass_a))
            .cursor(if self.pointed.is_some() {
                CursorStyle::PointingHand
            } else {
                CursorStyle::Arrow
            })
            .on_key_down(cx.listener(Self::key_down))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::pressed))
            .on_mouse_move(cx.listener(Self::pointer_moved))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::released))
            .on_hover(cx.listener(|this, over: &bool, _, cx| {
                if !*over && this.pointed.take().is_some() {
                    cx.notify();
                }
            }))
            .child(
                canvas(
                    move |bounds, window, cx| {
                        let factor = window.scale_factor();
                        layout.update(cx, |office, _| office.lay_out(bounds, factor));
                    },
                    move |bounds, (), window, cx| {
                        painter.update(cx, |office, cx| office.paint(bounds, window, cx));
                    },
                )
                .absolute()
                .size_full(),
            )
            .children(self.render_card())
            .when(empty, |office| {
                office.child(
                    div()
                        .absolute()
                        .top(px(16.))
                        .w_full()
                        .flex()
                        .justify_center()
                        .child(
                            div()
                                .px(px(12.))
                                .py(px(7.))
                                .rounded(px(8.))
                                .bg(hsla(chrome.sidebar).opacity(1.))
                                .text_size(px(14.))
                                .text_color(hsla(chrome.text))
                                .child(hint),
                        ),
                )
            })
            .child(self.render_zoom(cx))
    }
}

#[cfg(test)]
mod tests;
