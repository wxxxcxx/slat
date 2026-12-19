# Ticket 02: Budgeted Off-Space Window Discovery & AX Fact Hydration

## Goal

Discover windows on non-active `UserDesktop` Spaces and hydrate their essential AX facts (`AXRole`, `AXSubrole`, `AXMinimumSize`, `AXMaximumSize`, `AXTitle`) via `Reach::OffSpace` under a strict per-tick budget that yields to foreground interaction/animation, so background Spaces can safely admit standard windows without blocking the active Space.

## Requirements

1. **Off-Space AX Fact Reader** (`crates/spool-platform/`):
   - Expose a bounded platform capability (reusing `accessibility/remote.rs` `_AXUIElementCreateWithRemoteToken` and its `(pid, CGWindowID)` cache) to read core AX facts (`role`, `subrole`, `min_size`, `max_size`, `title`, `frame`) for a specific `(pid, window_id)` on a non-active Space.
   - Respect the existing remote-scan budget; never block indefinitely; surface failures visibly (never panic or unwrap).
2. **Background `UserDesktop` Space Discovery & Admission** (`crates/spool-daemon/src/engine_host/`):
   - Identify non-active `UserDesktop` Spaces (`SpaceType::UserDesktop`, strictly excluding `FullscreenApp` and `Other`) from display Space inventory.
   - When `spool` starts up or when global membership detects new/unhydrated windows on a background `UserDesktop` Space, enqueue those `(SpaceId, WindowId)` items into a bounded background pre-layout discovery queue.
   - Drain the queue incrementally in the reconcile/tick loop:
     - **Foreground-yielding**: skip draining whenever the foreground Space has an active layout transition, split-handle drag, or window slot drag in progress;
     - **Per-tick budget**: process at most a small fixed budget per tick (e.g., 1–2 uncached remote-token lookups per tick, or cached lookups within a tight cap) so foreground hotkeys and animations stay responsive;
     - **Standard-window admission**: apply the exact same admission filter as foreground windows once AX facts are hydrated—non-standard windows (dialogs, sheets, popovers) are rejected and NOT added to the tiling tree;
     - Once a background `UserDesktop` Space's windows are hydrated and admitted into its `KnownSpaces` state, mark that background Space dirty for Ticket 03's instant pre-layout pass.
3. **Deterministic Tests**:
   - Background `UserDesktop` Space windows are discovered and admitted after AX hydration; non-standard windows (e.g., `AXDialog` / `AXSheet`) are filtered out;
   - `FullscreenApp` Spaces are strictly skipped;
   - Queue yields when foreground interaction/transition is active and respects per-tick budget without stalling.

## Acceptance Criteria

- Off-Space AX fact hydration reuses `remote.rs` cache and respects budget.
- Background `UserDesktop` Spaces safely admit standard windows and reject non-standard windows without mutating `current_space()` or disturbing foreground focus.
- Foreground interaction/transition strictly takes priority over background queue draining.
- All 7 deterministic verification gates pass.
