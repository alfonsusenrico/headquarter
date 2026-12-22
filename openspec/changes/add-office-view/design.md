# Design: office view

## Context

The app already holds everything the office shows. `Workspace` keeps the merged `sessions` and
`groups` of every host, and `sidebar/model.rs` turns them into statuses (`Glyph::of`,
`sidebar::beside`). `render_pane` in `workspace/header.rs` already swaps the terminal for another
full page (What's New), and `open()` already leaves that page.

A GPUI trial replayed 48 recorded frames of the preview (84 sprites a frame). Sprites enlarged
beforehand matched the ideal picture in every pixel at about 3% of one core. Sprites stretched by
the graphics card were blurry (19% of pixels off), and composing the whole picture each frame took
about 30% of a core.

## Goals and non-goals

- **Goals:** true to the live statuses, sharp at every display scale, cheap, no cost when closed.
- **Non-goals:** see the proposal. The sidebar stays the complete, precise list. The office is a
  second way to look at it, never the only place where something can be seen or done.

## Decisions

### D1. Inside the app, drawn with GPUI

Rejected: a page in a browser. It needs a local web server, which the project does not have, and
it cannot open a session directly.

### D2. A page over the terminal pane

`Workspace` gets an `office: Option<Entity<OfficeView>>`. While it is set, `render_pane` shows it in
place of the session's header and terminal. `self.pane` is left alone, so the session stays attached
and returns exactly as it was. What's New is drawn over the office when both are open.

- `open()` closes the office, so a click in the sidebar, a notification, ⌘J, ⌘K and a new session
  all lead to a terminal as they do today. This includes opening the session already in the pane,
  where `open()` returns early.
- ⌘2 (Focus Terminal) and ⌘T (Shell Panel) close the office first, since both act on the terminal.
- Opening the office takes the keyboard from the terminal. Typing then never reaches an agent, and a
  reply is not marked seen, because `watching()` requires the terminal to have focus.
- Closing a modal window over the office leaves the office shown and gives the keyboard to the
  sidebar, as `close_modal()` does today.
- The office is not remembered across restarts.

Rejected: a new `Pane` variant, which would drop the attached terminal and attach it again on
return. Also rejected: a separate window, which is more to build and can follow later.

### D3. Built from the sidebar's own model

The office takes the workspace's merged sessions and groups after each change and asks the same
functions as the sidebar for status, title, group and host. One room per group in sidebar order,
folded or not, plus "Ungrouped" when it has sessions. Room colours come from `Theme::group_color`.
The sidebar and the office therefore cannot disagree.

### D4. What each state looks like

| State | In the office |
| --- | --- |
| Working | Types at their desk, screen lit |
| Needs you | Queues in "Your office", longest wait first, with `?` for a question and `!` for anything else |
| Idle, not read | Stands at their desk with an envelope |
| Idle | Wanders between the lounge, games, courtyard and campfire, and chats in pairs |
| Inactive | Walks home, then a lit window in the apartment building |
| Background agents or commands | Up to 3 small robots, or a server box, at the desk, with any state above |
| Starting (new) | Walks in and sits at their desk, screen dark, until the agent is ready |
| Running in another terminal (new) | Stands on the path outside, labelled "ext", with no status |
| Computer unreachable (new) | Stays put, greyed, without moving |
| agy plan to review (new) | At their desk with a violet clipboard |
| Open on a phone (new) | As their state, with a phone mark beside the name |

- Every state differs by place, pose or symbol, never by colour alone.
- Desks are shared: one for each person in, plus one spare when someone in that room is home. A room
  sign says "2 of 8" when some are home.
- When "Your office" is full, the rest of the queue waits at their own desks with the same bubble.
- An inactive session whose folder is gone is also at home. Opening it explains, as today.

### D5. Layout, seating and walking are plain functions

`office/plan.rs` (rooms, desks, scale), `office/seating.rs` (who goes where) and `office/route.rs`
(shortest path through doors) take sessions and a size and return data, with no GPUI types. They
port the accepted preview's rules and are unit tested. Random choices (idle spots, the cat) use a
small seeded generator, so tests repeat and no dependency is added.

In a narrow pane, such as half a laptop screen beside the sidebar, the courtyard and the games move
to a second line under your office and the lounge, so the whole office still shows. The plan picks
whichever arrangement hides least and then draws largest (added while building, 2026-12-22).

When the office opens, everyone is placed where they belong. Only later changes make people walk.
If no path exists, a person is placed at the destination rather than left stuck.

### D6. Artwork in code, enlarged once

Sprites are pixel maps and rectangles in Rust (`office/art.rs`), ported from the preview, with a
dark and a light palette chosen by `Theme::mode`. A person's looks come from a hash of the session
id, so they stay the same person. The agent is told apart by headwear (beanie, headphones, cap).

Each sprite is enlarged once to whole device pixels and drawn one to one, because GPUI smooths any
image it stretches. Enlarged images are rebuilt when the theme, the display scale or the zoom
changes, and released from the graphics card when replaced or when the office closes.

Names are drawn as normal text over the picture, so they stay readable at any scale.

Rejected: PNG sprite sheets (two themes would mean two sets of files, and they are harder to review),
free sprite packs (licences to track and a style that is not ours), and composing the picture on the
processor (ten times the cost).

### D7. Motion

The office view has its own clock at 12 frames a second (`MotionRate::Pulse`'s step), and it
keeps the time for the sidebar's motion too while the office is open. Two clocks drew the window up to
16 times a second and cost 7.5 to 8.8% of a core instead of 5.7 to 5.9%. It runs only while the office
is shown and `window_visible` is true. Closing the office drops it. Coming back to a visible window places everyone where they now belong.

With reduced motion the clock never runs. The office is a still picture that is redrawn when a
session changes, with people placed directly.

**Known limit:** `settings::reduce_motion()` reads the system setting on macOS only. On Linux and
Windows it is always false today, so the office moves there until it is closed. Reading that setting
on those systems is a separate change.

The clock notifies the office view, and the workspace only on the steps the sidebar needs, so the
cached sidebar is reused on the others.

### D8. Using it

- Pointing at a person or a lit window shows a card: name, agent and group, state and age, and any
  background work, phone or host. Clicking opens the session.
- Arrow keys move to the nearest person in that direction, Enter opens, Escape closes the office.
- The scene is fitted to the pane at the largest whole-number scale. The preview's −, Fit and +
  buttons stay, and dragging moves the view when it does not fit.
- With no sessions, the office is empty and says how to start one.

### D9. Shortcut

⌘3 follows ⌘1 (sidebar) and ⌘2 (terminal), and is free. It is one more row in `SHORTCUTS`, so the
Keyboard Shortcuts window lists it by itself. Its shifted key `#` covers Linux and Windows layouts
that report it. Rejected: a letter such as ⌘E, which is harder to remember next to 1 and 2.

## Failure behaviour

- An image GPUI refuses to paint is skipped and logged once, without session data. The rest is drawn.
- A pane too small for the smallest scale shows part of the office, which can be dragged.
- A host that drops greys its people. It never empties a room.

## Privacy

Names and titles are only drawn, exactly as in the sidebar. Nothing about the office is stored, and
the log never carries a name, title or folder.

## Compatibility and rollback

No stored data, protocol or setting changes. Reverting the merge removes the feature completely.

## Risks

- **Cost above the trial**, from name labels and the live sidebar. Measured in task 5.2 against a
  limit of 6% of one core. Above it, work stops and the owner decides.
- **Large displays** need a floor picture bigger than the trial's 2872 x 1828 pixels. If a graphics
  card refuses it, the floor is cut into tiles.
- **Linux and Windows** drawing has not been tried. CI proves that it builds and that its tests pass,
  not how it looks.
- **Many sessions:** with 30 active at once the preview shrinks noticeably. Accepted.

## Open questions

None that block the work. The new looks in D4 are settled with the owner in task 4.1.
