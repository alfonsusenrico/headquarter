# Verification: add-office-view

- **Revision:** `feat/office-view` @ a85ce9c. This record is in the commit that follows it.
- **Date and environment:** 2026-12-22, macOS 27.0 (arm64, 60 Hz Retina display, scale factor 2), Rust 1.99.1.
- **Data used:** 16 sessions of stand-in agents (shell scripts) in an isolated `HQ_DATA_DIR`,
  `HQ_CONFIG_DIR` and `HOME`. No real agent and no owner session was opened.

## Checks

| Check | Command or method | Result |
| --- | --- | --- |
| Format, lint, tests, dependency policy, OpenSpec | `./scripts/check` | Passed (exit 0): 807 tests, 0 failed, 1 ignored (a timing measurement). OpenSpec 19 of 19. |
| People, rooms, layout, seating, paths (tasks 1.1 to 1.3) | `cargo test -p hq-app office::` | Passed: 42 tests. Layouts run on 7 pane sizes with 0 to 90 people. |
| Artwork (2.1) | `the_whole_scene_is_drawn_in_both_modes` | Passed. Pictures: `research/evidence/office-view/scene-dark.png`, `scene-light.png`. |
| Sharpness on the graphics card (2.2) | `the_graphics_card_draws_every_pixel_as_the_artwork_has_it`, off-screen Metal, scale factor 2, both modes | Passed. More than 1 million pixels in each mode, none off by more than 3 of 255. The difference comes from rounding where lamp glows overlap (2421 pixels in the dark mode, by exactly 3). |
| Whole device pixels at scale factors 1, 1.25, 1.5 and 2 (2.2) | `pictures_lie_on_whole_device_pixels` | Passed, by arithmetic only. |
| Pictures reused and released (2.2) | `pictures_are_kept_while_used_and_released_after` | Passed. |
| Opening and leaving (3.1) | Running app, by keyboard and menu | Passed: ⌘3 opens and closes, Escape returns to the same terminal with its keyboard, "zzz" typed in the office never reached the agent while "go" typed in the terminal did, ⌘2 and ⌘T leave the office. A restart opens on the last session. |
| A reply behind the office (3.1) | Running app, window in front | Passed: the session stayed "idle, not read yet" in `hq ls`, with an envelope at its desk, until opened. |
| Shortcut, menu, buttons (3.2) | Table tests, running app | Passed. |
| Motion and its stops (3.3) | Tests with a simulated clock | Passed: 12 steps a second shown, none hidden, none with reduced motion. |
| Pointing, clicking, dragging, arrows, card (3.4) | GPUI tests with simulated input; card also seen in a temporary build | Passed. |
| CPU, release build, 16 sessions, 6 working (5.2) | `ps` CPU time over 7 s, three alternating samples | Office open 5.9, 5.7, 5.9% of one core. Closed 3.0, 2.4, 2.9%. The limit is 6%. |
| CPU, window hidden (5.2) | The same over 10 s, before the shared clock | 0%. |
| Frames of the whole window (5.2) | Temporary build that counts | 11 to 14 in each clock second, sidebar included, except one second of 46 while the window was being resized. |
| Contrast (5.3) | `names_are_readable_in_both_modes` | Passed: at least 4.5:1 for names on five floors, room names, counts and the chosen name. |
| Nothing kept (5.3) | Search for session names in the app's state file, its log and the host's log | None found. |

## Changed while building

- **Narrow panes:** the first build cut the office off in a half-screen window. The courtyard and the
  games now move to a second line (design D5).
- **CPU:** the first build cost 7.5 to 8.8%, above the limit. The office's clock now moves the sidebar
  too, so both share a frame (design D7).
- **Names:** people outside the view had their names pulled to its edge. They are no longer drawn, and
  people standing still get longer names where there is room.

## Not verified

- **Margin of the CPU limit:** it is met by 0.1 to 0.3 points, in a window of 846 x 1063 points. A
  larger window, more sessions or a busy machine can go above it.
- **Scale factor 1 on a real display.**
- **Linux and Windows on real screens.** Neither build has been compiled for this change yet; the pull
  request's checks do that.
- **Mouse in the running app:** clicking, dragging and the zoom buttons were tested only with simulated input.
- **macOS's reduced motion setting switched on:** tested with the flag only, the system setting was not changed.
- **A real paired host or phone**, and an owner's own terminal session: tested as data only.
- **Symbols' contrast** (envelope, "?", "!") was judged by eye.

## Awaiting owner confirmation

- Task 4.1: trying the office, and settling the looks of starting, "ext", unreachable, agy plan and phone.
