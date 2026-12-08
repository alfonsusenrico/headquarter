# Tasks

- [x] Remove `Section::Replied`, `Item::RepliedHeader`, and `replied_collapsed` from `sidebar/model.rs` and `workspace.rs`.
- [x] Add `glyph::background_unread` (Option A) and wire it in `workspace.rs::render_row`.
- [x] Add `offscreen_replied` / `session_y` in `sidebar/model.rs` and render centered floating top/bottom pills + scroll-and-open jump handler in `workspace.rs`.
- [x] Add unit tests in `sidebar/model.rs` and spec delta in `specs/session-sidebar/spec.md`.
- [x] Run fmt, clippy, `hq-protocol` + `hq-app` tests, and `openspec validate --all --strict`.
