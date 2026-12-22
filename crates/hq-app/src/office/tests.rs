//! The view itself: pointer, keyboard, motion and pictures.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext};
use hq_protocol::SessionInfo;
use hq_signals::status::Status;

use super::cast::tests::{elsewhere, session};
use super::seating::tests::cast_of;
use super::*;

/// A working day: every state, in two groups and "Ungrouped".
fn day() -> Vec<SessionInfo> {
    let mut sessions: Vec<SessionInfo> = [
        ("landing-hero", Status::Working, Some(1)),
        ("pricing-page", Status::NeedsYou, Some(1)),
        ("launch-email", Status::DoneUnread, Some(1)),
        ("og-images", Status::Done, Some(1)),
        ("auth-refresh", Status::Working, Some(2)),
        ("api-fix", Status::Done, Some(2)),
        ("db-migration", Status::NeedsYou, Some(2)),
        ("load-test", Status::Inactive, Some(2)),
        ("queue-retry", Status::Inactive, Some(2)),
        ("old-terminal", Status::Working, None),
        ("agy-plan", Status::Done, None),
        ("on-the-phone", Status::Working, None),
        ("server-job", Status::Working, None),
    ]
    .into_iter()
    .enumerate()
    .map(|(index, (name, status, group))| {
        let mut session = session(name, status);
        session.created_at = index as u64;
        session.group = group;
        session.agent = hq_signals::event::Agent::ALL[index % 3];
        session
    })
    .collect();
    sessions[4].background.agents = 3;
    sessions[5].background.commands = 1;
    sessions[6].needs_reason = Some(NeedsReason::Question);
    sessions[8].starting = true;
    sessions[9].external = elsewhere();
    sessions[10].review = true;
    sessions[11].phone = Some("Phone".to_owned());
    sessions
}

fn day_cast() -> Cast {
    let mut cast = cast_of(&day());
    let away = cast.members.last_mut().expect("someone");
    (away.away, away.host) = (true, Some("server".to_owned()));
    cast
}

struct Test<'a> {
    view: Entity<OfficeView>,
    events: Rc<RefCell<Vec<OfficeEvent>>>,
    cx: &'a mut VisualTestContext,
}

fn open(cx: &mut TestAppContext, cast: Cast, still: bool) -> Test<'_> {
    cx.update(gpui_component::init);
    let events = Rc::new(RefCell::new(Vec::new()));
    let heard = events.clone();
    let (view, cx) = cx.add_window_view(|window, cx| {
        let entity = cx.entity();
        cx.subscribe(&entity, move |_: &mut OfficeView, _, event, _| {
            heard.borrow_mut().push(OfficeEvent::clone(event));
        })
        .detach();
        let view = OfficeView::new(cast, &Theme::dark(), still, true, None, cx);
        window.focus(&view.focus, cx);
        view
    });
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    Test { view, events, cx }
}

impl Test<'_> {
    fn draw(&mut self) {
        self.cx.update(|window, cx| window.draw(cx).clear(cx));
    }

    fn wait(&mut self, time: Duration) {
        self.cx.executor().advance_clock(time);
        self.cx.run_until_parked();
    }

    fn read<R>(&mut self, read: impl FnOnce(&mut OfficeView) -> R) -> R {
        self.view.update(self.cx, |office, _| read(office))
    }

    /// Where a session is, as the window measures it.
    fn place(&mut self, id: &str) -> Point<Pixels> {
        self.read(|office| {
            let (_, x, y) = scene::places(&office.world)
                .into_iter()
                .find(|(other, ..)| *other == id)
                .expect("in the office");
            let frame = office.world.frame();
            let scale = office.world.plan.scale as f32;
            let along = |camera: i32, at: f32| px((camera as f32 + at * scale) / frame.factor);
            office.pane.origin + point(along(office.camera.0, x), along(office.camera.1, y))
        })
    }

    fn heard(&self) -> Vec<OfficeEvent> {
        self.events.borrow().clone()
    }
}

#[gpui::test]
fn a_click_opens_a_person_or_someone_at_home(cx: &mut TestAppContext) {
    let mut office = open(cx, day_cast(), true);
    office.draw();
    for id in ["pricing-page", "load-test"] {
        let at = office.place(id);
        office.cx.simulate_click(at, Modifiers::none());
    }
    let open = |id: &str| OfficeEvent::Open(id.to_owned());
    assert_eq!(office.heard(), [open("pricing-page"), open("load-test")]);
}

#[gpui::test]
fn dragging_across_a_person_opens_nothing(cx: &mut TestAppContext) {
    let mut office = open(cx, day_cast(), true);
    office.draw();
    office
        .view
        .update(office.cx, |office, cx| office.zoom_to(4, cx));
    office.draw();
    let before = office.read(|office| office.camera);
    let from = office.read(|office| office.pane.center());
    let to = from - point(px(60.), px(40.));
    let (cx, none) = (&mut *office.cx, Modifiers::none());
    cx.simulate_mouse_down(from, MouseButton::Left, none);
    cx.simulate_mouse_move(to, MouseButton::Left, none);
    cx.simulate_mouse_up(to, MouseButton::Left, none);
    assert!(office.heard().is_empty());
    assert_ne!(office.read(|office| office.camera), before);
    // "Fit" shows everything again.
    office
        .view
        .update(office.cx, |office, cx| office.zoom_to(0, cx));
    assert_eq!(
        office.read(|office| office.camera),
        office.read(|office| office.fitted_camera())
    );
}

#[gpui::test]
fn the_keyboard_alone_chooses_opens_and_leaves(cx: &mut TestAppContext) {
    let mut office = open(cx, day_cast(), true);
    office.draw();
    office.cx.simulate_keystrokes("enter");
    assert!(office.heard().is_empty(), "nobody is chosen yet");
    office.cx.simulate_keystrokes("down");
    let first = office.read(|office| office.chosen.clone());
    office.cx.simulate_keystrokes("right");
    let second = office.read(|office| office.chosen.clone()).expect("chosen");
    assert_ne!(first.as_deref(), Some(second.as_str()));
    office.cx.simulate_keystrokes("a enter escape");
    assert_eq!(
        office.heard(),
        [OfficeEvent::Open(second), OfficeEvent::Leave]
    );
}

#[gpui::test]
fn it_moves_12_times_a_second_only_while_it_can_be_seen(cx: &mut TestAppContext) {
    let mut office = open(cx, day_cast(), false);
    let step = |office: &mut Test| office.read(|office| office.world.step);
    for _ in 0..24 {
        office.wait(MOTION_STEP);
    }
    let seen = step(&mut office);
    assert!((23..=24).contains(&seen), "{seen} steps in 2 seconds");

    office
        .view
        .update(office.cx, |office, cx| office.set_visible(false, cx));
    office.wait(Duration::from_secs(5));
    assert_eq!(step(&mut office), seen, "hidden");
    office
        .view
        .update(office.cx, |office, cx| office.set_visible(true, cx));
    office.cx.run_until_parked();
    for _ in 0..12 {
        office.wait(MOTION_STEP);
    }
    assert!((11..=12).contains(&(step(&mut office) - seen)));
}

#[gpui::test]
fn reduced_motion_keeps_it_still(cx: &mut TestAppContext) {
    let mut office = open(cx, day_cast(), true);
    office.wait(Duration::from_secs(5));
    assert_eq!(office.read(|office| office.world.step), 0);
    // A change still shows, without walking.
    let mut cast = day_cast();
    cast.members[0].state = State::Idle;
    office.view.update(office.cx, |office, cx| {
        office.follow(cast, &Theme::dark(), true, cx);
    });
    office.wait(Duration::from_secs(5));
    let walking = office.read(|office| office.world.walkers.iter().any(|w| w.walking()));
    assert!(!walking && office.read(|office| office.motion.is_none()));
}

#[gpui::test]
fn pictures_are_kept_while_used_and_released_after(cx: &mut TestAppContext) {
    let mut office = open(cx, day_cast(), false);
    office.draw();
    let first = office.read(|office| office.pictures.held());
    assert!(first > 20, "{first}");
    let mut most = 0;
    for _ in 0..600 {
        office.wait(MOTION_STEP);
        office.draw();
        most = most.max(office.read(|office| office.pictures.held()));
    }
    assert!(most < 1200, "{most} pictures at once");
    let Test { view, cx, .. } = &mut office;
    cx.update(|window, cx| view.update(cx, |office, _| office.release(window)));
    assert_eq!(office.read(|office| office.pictures.held()), 0);
}

#[gpui::test]
fn an_empty_office_and_a_change_of_theme_are_drawn(cx: &mut TestAppContext) {
    let mut office = open(cx, Cast::default(), true);
    office.draw();
    office.view.update(office.cx, |office, cx| {
        office.follow(day_cast(), &Theme::light(), true, cx);
    });
    office.draw();
    assert!(!office.read(|office| office.palette.dark()));
    assert_eq!(
        office.read(|office| office.world.walkers.len()),
        day().len()
    );
}

#[test]
fn a_card_says_what_the_sidebar_knows() {
    let mut cast = day_cast();
    cast.members[6].last_activity_at = 0;
    let lines = |id: &str| card_lines(&cast, cast.member(id).expect("listed"), 180_000);
    assert_eq!(
        lines("db-migration"),
        ["Claude Code · Ops", "needs you: question · 3m"]
    );
    assert_eq!(
        lines("auth-refresh")[1..],
        ["working", "3 agents in the background"]
    );
    assert_eq!(lines("old-terminal")[1], "running in another terminal · 3m");
    assert_eq!(lines("agy-plan")[2], "plan to review");
    assert_eq!(lines("on-the-phone")[2], "open on Phone");
    assert_eq!(lines("server-job")[2], "on server, cannot be reached");
}

/// Composes the whole picture in both modes. With `HQ_OFFICE_PICTURES` set to a folder,
/// it keeps them there to look at.
#[test]
fn the_whole_scene_is_drawn_in_both_modes() {
    let frame = Frame {
        width: 2872,
        height: 1828,
        factor: 2.,
    };
    let mut world = World::new(day_cast(), frame, false, 7);
    (0..40).for_each(|_| world.advance());
    for (name, theme) in [("dark", Theme::dark()), ("light", Theme::light())] {
        let palette = Palette::of(&theme);
        let (width, height) = (world.plan.width * TILE, world.plan.height * TILE);
        let floor = art::floor(&world.plan, &palette);
        let mut picture = pen::Picture::of(&floor, 0, 0, width, height);
        let bare = picture.clone();
        let mut wardrobe = Wardrobe::default();
        for item in scene::items(&world, &palette, &mut wardrobe, Some("landing-hero")) {
            picture.draw(&item.rects, 0, 0);
        }
        assert!(picture.pixels.iter().all(|pixel| pixel[3] == 255), "{name}");
        let changed = picture
            .pixels
            .iter()
            .zip(&bare.pixels)
            .filter(|(one, two)| one != two)
            .count();
        assert!(changed > 20_000, "{name}: {changed} pixels");
        if let Some(folder) = std::env::var_os("HQ_OFFICE_PICTURES") {
            let by = world.plan.scale;
            let mut pixels = picture.enlarged(0..width, 0..height, by);
            for pixel in pixels.as_chunks_mut::<4>().0 {
                pixel.swap(0, 2);
            }
            let path = std::path::Path::new(&folder).join(format!("scene-{name}.png"));
            image::RgbaImage::from_raw((width * by) as u32, (height * by) as u32, pixels)
                .expect("sized above")
                .save(path)
                .expect("saved");
        }
    }
}

/// The scene over the whole window, without the names.
#[cfg(target_os = "macos")]
struct SceneOnly(Entity<OfficeView>);

#[cfg(target_os = "macos")]
impl Render for SceneOnly {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let view = self.0.clone();
        canvas(
            |_, _, _| (),
            move |bounds, (), window, cx| {
                view.update(cx, |office, _| {
                    office.lay_out(bounds, window.scale_factor());
                    office.paint_scene(bounds, window);
                });
            },
        )
        .size_full()
    }
}

/// Drawn by the graphics card, every pixel is the one the artwork asks for: nothing is
/// smoothed, shifted or cut (add-office-view D6). Rounding adds up to 3 of 255 where the
/// lamps' glows overlap, each a stack of translucent layers.
#[cfg(target_os = "macos")]
#[test]
fn the_graphics_card_draws_every_pixel_as_the_artwork_has_it() {
    use std::sync::Arc;

    use gpui::{AppContext, HeadlessAppContext};

    let mut cx = HeadlessAppContext::with_platform(
        Arc::new(gpui::NoopTextSystem::new()),
        Arc::new(()),
        gpui_platform::current_headless_renderer,
    );
    for theme in [Theme::dark(), Theme::light()] {
        let window = cx
            .open_window(size(px(1100.), px(700.)), |_, cx| {
                let office = cx.new(|cx| {
                    let mut view = OfficeView::new(day_cast(), &theme, false, true, None, cx);
                    (0..40).for_each(|_| view.world.advance());
                    view
                });
                cx.new(|_| SceneOnly(office))
            })
            .expect("a window");
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
            .expect("drawn");
        let shot = cx.capture_screenshot(window.into()).expect("a picture");
        let (ideal, camera, by, held) = cx
            .update_window(window.into(), |root, _, cx| {
                let root = root.downcast::<SceneOnly>().expect("the scene");
                let office = root.read(cx).0.clone();
                office.update(cx, |office, _| {
                    let plan = &office.world.plan;
                    let (width, height) = (plan.width * TILE, plan.height * TILE);
                    let floor = art::floor(plan, &office.palette);
                    let mut ideal = pen::Picture::of(&floor, 0, 0, width, height);
                    let (world, palette) = (&office.world, &office.palette);
                    for item in scene::items(world, palette, &mut office.wardrobe, None) {
                        ideal.draw(&item.rects, 0, 0);
                    }
                    (ideal, office.camera, plan.scale, office.pictures.held())
                })
            })
            .expect("the ideal");
        assert!(held > 20, "{held} pictures");
        let (mut compared, mut wrong) = (0, 0);
        for (x, y, pixel) in shot.enumerate_pixels() {
            let art = |at: u32, from: i32| (at as i32 - from).div_euclid(by);
            let (column, row) = (art(x, camera.0), art(y, camera.1));
            if !(0..ideal.width).contains(&column) || !(0..ideal.height).contains(&row) {
                continue;
            }
            compared += 1;
            let wanted = ideal.pixels[(row * ideal.width + column) as usize];
            let same = (0..3).all(|part| pixel.0[part].abs_diff(wanted[part]) <= 3);
            wrong += usize::from(!same);
        }
        assert!(compared > 1_000_000, "{compared} pixels compared");
        assert_eq!(wrong, 0, "of {compared} pixels");
    }
}

/// At any scale factor, pictures start and end on whole device pixels.
#[test]
fn pictures_lie_on_whole_device_pixels() {
    for factor in [1., 1.25, 1.5, 2.] {
        let view = View {
            left: 341,
            top: -57,
            scale: 3,
            factor,
        };
        let area = view.area(17, 23, 11, 9);
        let device = |value: Pixels| f32::from(value) * factor;
        for (got, wanted) in [
            (device(area.origin.x), 341. + 51.),
            (device(area.origin.y), -57. + 69.),
            (device(area.size.width), 33.),
            (device(area.size.height), 27.),
        ] {
            assert!(
                (got - wanted).abs() < 0.01,
                "{got} for {wanted} at {factor}"
            );
        }
    }
}

/// WCAG AA for names and counts, on the tag over any floor and on the wall.
#[test]
fn names_are_readable_in_both_modes() {
    let luminance = |Color([r, g, b, _]): Color| {
        let part = |value: u8| {
            let value = f64::from(value) / 255.;
            if value <= 0.04045 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * part(r) + 0.7152 * part(g) + 0.0722 * part(b)
    };
    let contrast = |one: Color, two: Color| {
        let (one, two) = (luminance(one), luminance(two));
        (one.max(two) + 0.05) / (one.min(two) + 0.05)
    };
    let over = |Color([r, g, b, a]): Color, under: Color| {
        let mix = |top: u8, low: u8| {
            let share = f64::from(a) / 255.;
            (f64::from(top) * share + f64::from(low) * (1. - share)).round() as u8
        };
        Color([
            mix(r, under.0[0]),
            mix(g, under.0[1]),
            mix(b, under.0[2]),
            255,
        ])
    };
    for theme in [Theme::dark(), Theme::light()] {
        let palette = Palette::of(&theme);
        let colors = LabelColors::of(&palette);
        for (name, floor) in [
            ("grass", palette.grass_a),
            ("wood", palette.wood_a),
            ("hall", palette.hall_a),
            ("path", palette.path_b),
            ("home", palette.home),
        ] {
            let tag = contrast(colors.text, over(palette.label, floor));
            assert!(tag >= 4.5, "{:?} tag on {name}: {tag:.1}", palette.mode);
        }
        for (name, text, back) in [
            ("room name", colors.text, palette.wall),
            ("room count", colors.count, palette.wall),
            ("chosen", colors.chosen, colors.text),
        ] {
            let found = contrast(text, back);
            assert!(found >= 4.5, "{:?} {name}: {found:.1}", palette.mode);
        }
    }
}
