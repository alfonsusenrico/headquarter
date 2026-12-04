# Tasks

Status: approved by owner on 2026-12-04 (D2.1 = Option A).

- [x] 1.1 Add `done_unread`, `Layout::replied`, and `GroupSection::unread` in `crates/hq-protocol/src/sidebar.rs` with unit tests (`replied_lists_done_unread_newest_first_and_counts_per_group`).
- [x] 1.2 Add `Section::Replied`, `Item::RepliedHeader`, `GroupHeader::unread`, `RailItem::Chip::unread`, `next_replied`, and `unread_note` in `crates/hq-app/src/sidebar/model.rs` with unit tests (`replied_strip_folds_and_next_replied_cycles_newest_first`).
- [x] 1.3 Render the collapsible `"Replied"` strip (`workspace.rs`), collapsed-group unread dot/bar (`groups.rs`), rail session & chip unread dots (`rail.rs`), and `Shortcut::NextReplied` (`shortcuts.rs`, `workspace.rs`).
- [x] 1.4 Run workspace checks, Android checks, and strict OpenSpec validation, recording results in `verification.md`.
