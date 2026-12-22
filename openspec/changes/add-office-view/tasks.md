# Tasks

Branch: `feat/office-view`. No task starts before the owner approves this change.

## 1. The office as plain data

- [x] 1.1 Build the office's people and rooms from the merged sessions and groups with the sidebar's own status functions (D3, D4). Evidence: unit tests for every state in D4's table, two hosts sharing a group, folded groups, and "Ungrouped".
- [x] 1.2 Port layout, scale and desks to `office/plan.rs` (D4, D5). Evidence: unit tests at 5 pane sizes with 0, 16 and 30 sessions: every person in has a desk, no two rooms or desks overlap.
- [x] 1.3 Port seating and walking to `office/seating.rs` and `office/route.rs` (D5). Evidence: unit tests that every spot is reachable, the queue keeps its order and overflows to desks, desks are freed and reused, and a fixed seed repeats.

Expected Result: `cargo test -p hq-app office` passes, and nothing on screen has changed.

## 2. Artwork

- [x] 2.1 Port the sprites and both palettes to `office/art.rs`, and draw the five new looks of D4 (D6). Evidence: a test that composes a full scene, and dark and light pictures of it in `research/evidence/office-view/`.
- [x] 2.2 Enlarge sprites to whole device pixels, with reuse and release (D6). Evidence: a GPUI capture that matches the ideal picture in every pixel at scale factor 2, a test that pictures lie on whole device pixels at factors 1 to 2 (GPUI's off-screen window is fixed at 2), and a test that replaced images are released.

Expected Result: a still office, sharp in both themes, next to the accepted preview for comparison.

## 3. The live view

- [x] 3.1 Add `OfficeView` and show it in `render_pane`, with focus, `open()`, modal windows, What's New, ⌘2 and ⌘T as in D2. Evidence: each scenario of "Opening and leaving the office" in the running app (`Workspace` connects to hosts, so no test builds one), including that typed keys reach no session and an unread reply stays unread.
- [x] 3.2 Add the shortcut, menu item, sidebar button and rail button (D9). Evidence: the shortcut and menu table tests, updated, and the Keyboard Shortcuts window listing "Office".
- [x] 3.3 Add the motion clock with its stops (D7). Evidence: tests that it runs only while shown and visible, and never with reduced motion.
- [x] 3.4 Add the card, clicking, arrow keys, zoom and dragging (D8). Evidence: tests for picking a person, a window at home, and a drag that opens nothing.

Expected Result: the office works in a development build with sample sessions in an isolated `HQ_DATA_DIR`.

## 4. Owner review

- [ ] 4.1 The owner tries it, and settles the five new looks of D4. Evidence: the owner's answer with its date in `verification.md`, and the change updated with anything that differs.

Expected Result: the owner accepts how it looks and feels.

## 5. Verification

- [x] 5.1 Run `./scripts/check`. Evidence: its result with test counts, tied to the commit.
- [x] 5.2 Measure a release build with 16 sessions and the live sidebar: office open, closed, and window hidden. Evidence: CPU and frames a second in `verification.md`, at most 6% of one core and 12 frames a second open, and no office frames closed or hidden.
- [x] 5.3 Check contrast of names in both themes, reduced motion by test, and that the data folder and log gained no session names. Evidence: results in `verification.md`.
- [x] 5.4 Update `docs/architecture.md` and `AGENTS.md` (design surface). The changelog is written with the release. Evidence: the diff.

Expected Result: `verification.md` lists what passed, failed and was not run, including Linux and Windows on real screens.

## 6. Delivery, after the owner accepts

- [ ] 6.1 Sync the spec, archive the change, push `feat/office-view`, open one pull request, and watch the `linux` and `windows` checks. Evidence: `openspec validate --all --strict`, the pull request's address, and the verification record. The owner reviews and merges.

Expected Result: one green pull request, ready for the owner.
