# Ticket 03: Background UserDesktop Space Instant Pre-Layout

## Goal

Automatically lay out non-active `UserDesktop` Spaces in the background without animation (on startup and whenever a background Space's window membership changes), so switching to any Space shows all windows already in place with zero post-switch jumping.

## Requirements

1. **Targeted Background Space Instant Layout Pass** (`crates/spool-daemon/src/engine_host/layout.rs` & `space/sync.rs`):
   - Support running a settled layout pass for a specific background `SpaceId` (`layout_pass_state(Some(space_id), ...)` instead of mutating `spaces.current_space()`), guaranteeing the foreground Space's `current_space()`, active focus, Underlay focus border, and split handles are never disturbed.
   - Always use `InstantPresentation` (zero animation) and `WriteKind::Place { transition: Instant, reach: Reach::OffSpace, ... }` for background Space writes.
   - Never switch Spaces, never activate/raise windows, and never steal focus.
2. **Narrow Window (`SnapshotProxy`) Handling on Background Spaces**:
   - When a background Space window's target slot is narrower than its `min_size` (`WindowTileState::SnapshotProxy`):
     - Use Ticket 01's `present_on_space(window_id, target_space, slot_rect, StandInMode::Resident, content)` to create/place the stand-in on the background Space invisibly (off-screen + `alpha=0` → `orderFrontRegardless` → `move_to_space` → `setFrame` → `alpha=1`), preserving ADR-0021 (cover before park);
     - Only after `present_on_space` succeeds, park the real window via `Reach::OffSpace`;
     - If `present_on_space` returns `false`, do NOT park the real window—leave it untouched and enqueue `PendingRebuild` so the Space's first visible reconcile handles it safely.
3. **Trigger Points & Budget**:
   - Trigger background pre-layout when Ticket 02 finishes hydrating a dirty background `UserDesktop` Space (both post-startup and on background window add/remove/move), continuing to yield whenever the foreground Space is interacting or animating.
   - Skip `FullscreenApp` and non-`UserDesktop` Spaces.
4. **Docs, Tests & Real-Machine Regression**:
   - Update affected docs/tests that previously asserted invisible Spaces are never written (clearly distinguishing background `UserDesktop` instant pre-layout from `FullscreenApp` and foreground-yielding behavior).
   - Add deterministic tests verifying:
     - Background `UserDesktop` Space windows are laid out with `Instant` + `Reach::OffSpace` without touching foreground `current_space()` or focus;
     - Narrow background windows call `present_on_space` before `Park`, and skip `Park` + queue `PendingRebuild` when `present_on_space` fails;
     - `FullscreenApp` Spaces are never pre-laid out;
     - Zero layout animations are started for background Spaces.
   - Register `RM-BG-SPACE-LAYOUT-001` bidirectionally in `docs/agents/real-machine-regression.md` and `scripts/real-machine-regression` (pending human acceptance, unchecked).

## Acceptance Criteria

- Background `UserDesktop` Spaces are pre-laid out without animation on startup and background membership changes.
- Foreground Space focus, active transitions, and `current_space()` remain completely untouched.
- Narrow windows honor ADR-0021 via `present_on_space` with safe fallback.
- All 7 deterministic verification gates pass.
