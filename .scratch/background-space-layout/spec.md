# Background Space Instant Pre-Layout & Stand-in Direct Space Move

## Background & Goal

Currently, `spool` only runs real-window layout writes on **Visible Spaces** (the active Space of each display). When the user launches apps or starts `spool`, windows on non-active `UserDesktop` Spaces remain un-tiled until the user switches to those Spaces, at which point they visibly jump into place.

In addition, ADR-0024 previously assumed stand-in `NSWindow`s (`Transient | IgnoresCycle`, non-`Managed`, `can_join_all_spaces = false`) could not be moved to another Space and had to be destroyed and rebuilt whenever a window changed Spaces.

Real-machine prototyping on macOS 27.0.1 (`/tmp/proto-standin-space-move-report.md` & `.scratch/offspace-move/report.md`) proved two key capabilities:
1. **Off-Space real-window geometry writes work**: locating a background-Space window via `Reach::OffSpace` (`_AXUIElementCreateWithRemoteToken`, ~18–37ms hit, cached by `(pid, CGWindowID)`) and writing `AXPosition`/`AXSize` updates the window in place without switching Spaces or changing its Space ownership.
2. **Own-process stand-in Space moves work with zero flash**: for Spool's own `Transient | IgnoresCycle` (`!Managed`, `!CanJoinAllSpaces`) `NSWindow`, creating it invisibly at off-screen `(-10000, -10000)` with `alphaValue = 0.0` → `orderFrontRegardless()` → `SLSMoveWindowsToManagedSpace(cid, [wid], targetSpace)` (verified by `SLSCopySpacesForWindows` readback) → `setFrame(targetRect)` → `alphaValue = 1.0` cleanly places the stand-in on `targetSpace` with zero current-Space flash; subsequent `orderFrontRegardless()` keeps it on `targetSpace`. (Moving an unordered/hidden window before `orderFrontRegardless()` does NOT work because `orderFrontRegardless()` pulls it back to the current Space.)

## Scope

1. **Revise ADR-0024 & add stand-in direct Space move / zero-flash off-Space creation**:
   - Preserve `can_join_all_spaces = false` and `managed = false` (`Transient | IgnoresCycle`).
   - Add `move_to_space` and `present_on_space` to the stand-in presenter contract with readback verification and automatic fallback to `retire` + `PendingRebuild` on failure.
   - Reuse existing stand-ins directly when a managed window moves to another Space (no destroy/rebuild, preserving screenshot and chrome).
2. **Budgeted off-Space discovery & AX fact hydration**:
   - Discover and hydrate AX facts (`AXRole`, `AXSubrole`, `AXMinimumSize`, `AXMaximumSize`, `AXTitle`) for windows on non-active `UserDesktop` Spaces using `Reach::OffSpace` under a strict per-tick budget that yields whenever the foreground Space is actively interacting or animating.
   - Skip `FullscreenApp` and non-`UserDesktop` Spaces; filter out non-standard windows (dialogs, sheets, popovers).
3. **Background `UserDesktop` Space instant pre-layout**:
   - After startup and on background-Space membership changes, run an instant (zero-animation) layout pass on background `UserDesktop` Spaces using `InstantPresentation` + `Reach::OffSpace`.
   - Never animate, never switch Spaces, never steal focus, and never disturb the foreground Space's `current_space()` or active focus.
   - For narrow windows requiring `SnapshotProxy`, create/move their stand-in onto the background Space via `present_on_space` *before* parking the real window (preserving ADR-0021); if `present_on_space` fails, skip parking and queue `PendingRebuild` for when the Space becomes visible.

## Non-Goals

- Do NOT enable `can_join_all_spaces = true` or `managed = true` on stand-in windows.
- Do NOT pre-layout `FullscreenApp` Spaces.
- Do NOT block the foreground Space's hotkeys, drag, or layout transitions for background-Space scans.
- Do NOT add new external dependencies or relax lint/file-length baselines.

## Ticket Breakdown

1. `01-standin-direct-space-move.md` — Revise ADR-0024, implement `move_to_space` / zero-flash `present_on_space` on platform & domain, and reuse stand-ins across Space moves with fallback.
2. `02-bg-space-discovery-and-budget.md` — Budgeted, foreground-yielding off-Space window discovery and AX fact hydration for `UserDesktop` Spaces.
3. `03-bg-space-instant-prelayout.md` — Background `UserDesktop` Space instant pre-layout (normal windows + off-Space stand-ins), docs/tests updates, and real-machine regression registration.
