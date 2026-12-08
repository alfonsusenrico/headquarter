# Fix mobile chunked List buffering, moved-folder UX, and offline timer

Status: approved by the owner on 2026-12-08 (`research/notes/2026-12-08-v060-post-soak-audit.md`, PR 5).

## Why

The post-v0.6.0 audit found three mobile-core and Android UI defects:
1. During setup `Subscribe` + chunked `List`, interleaved `SessionChanged` / `GroupsChanged` / `UsageChanged` / `LastDevice` frames were applied before `shared.listed(...)`, which then clobbered them; runtime `SessionsChunk` frames in `serve_frames()` were also unguarded.
2. `hq-mobile::mirror::Row` did not expose `folder_exists`, `Mirror::past()` still offered moved-folder conversations, and Android's `InactiveScreen` offered a broken "Resume Session" button on missing folders.
3. Cold-start offline detection took ~68 s instead of 45 s (starting `since` only after the first dial timeout), Android Doze/sleep paused `delay()` without re-checking on `ON_RESUME`, `ComputerRow` and `ConnectionBanner` computed `isOffline` separately, and the amber breathing dot pulsed for `Off`/`NotKnown`/version-mismatch states.

## What Changes

- Buffer asynchronous push changes during setup `Subscribe` + chunked `List` in `crates/hq-mobile/src/link.rs` and replay them after `shared.listed(...)`; assemble any runtime `SessionsChunk` frames in `serve_frames()`.
- Expose `folder_exists: bool` on `hq_mobile::mirror::Row`, filter `!folder_exists` in `Mirror::past()`, and replace "Resume Session" with moved-folder guidance per agent in Android `InactiveScreen`.
- Stamp `initial_started` at `link::run()` start so cold-start offline notice triggers at 45 s total, add `LifecycleEventEffect(ON_RESUME)` + `while` recheck loop + single shared `isOffline` in `HomeScreen.kt`, and restrict the amber breathing dot to `Connecting` or active `Reconnecting`.

## Non-goals

- Protocol changes (stays on Protocol 18).
- Remote folder relocation from the phone (relocation stays desktop-only by design).

## Capabilities

No new capabilities added (`database`, `deployed` unchanged).
