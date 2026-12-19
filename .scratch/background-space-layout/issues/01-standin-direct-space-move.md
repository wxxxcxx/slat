# Ticket 01: Stand-in Direct Space Move & Zero-Flash Off-Space Creation (ADR-0024 Revision)

## Goal

Enable Spool's own `Transient | IgnoresCycle` (`!Managed`, `can_join_all_spaces = false`) stand-in windows to be moved directly to a target Space and created invisibly for a background Space without flashing the active Space, and reuse existing stand-ins when a window moves across Spaces instead of destroying and rebuilding them.

## Requirements

1. **Revise ADR-0024** (`docs/adr/0024-*.md`):
   - Keep `can_join_all_spaces = false`, `managed = false` (`Transient | IgnoresCycle`) unchanged.
   - Document the macOS 27.0.1 verified mechanism: for Spool's own process `NSWindow`, `SLSMoveWindowsToManagedSpace(cid, [wid], targetSpace)` followed by `SLSCopySpacesForWindows` readback succeeds on already-ordered `Transient | IgnoresCycle` windows.
   - Document the mandatory zero-flash creation sequence for a non-active target Space: create at off-screen `(-10000, -10000)` with `alphaValue = 0.0` → `orderFrontRegardless()` → `SLSMoveWindowsToManagedSpace` + readback → `setFrame(targetRect)` → `alphaValue = 1.0`. Explicitly note why moving an unordered/hidden window before `orderFrontRegardless()` is forbidden (AppKit pulls it back to the current Space on order-in).
   - Keep `retire` + `PendingRebuild` as the automatic fallback if `SLSMoveWindowsToManagedSpace` fails or readback does not match `targetSpace`.
2. **Domain / Platform Presenter Contract**:
   - Extend `StandInPresenter` (`crates/spool-domain/src/standin/presenter.rs`) with:
     - `fn move_to_space(&mut self, _stand_in: StandIn, _target_space: SpaceId) -> bool { false }`
     - `fn present_on_space(&mut self, stand_in: StandIn, _target_space: SpaceId, rect: Rect, mode: StandInMode, content: StandInContent) -> bool` (default returns `false` or delegates when target == current, keeping existing mocks compiling).
   - Implement in `SystemStandInPresenter` (`crates/spool-platform/src/system_standin/port.rs` & `skylight`):
     - `move_to_space`: invokes `SLSMoveWindowsToManagedSpace(cid, [wid], target_space)` on an already-shown proxy window, verifies via `SLSCopySpacesForWindows(cid, 0x7, [wid])` that the Space set equals `[target_space]`; returns `true` on verified match, `false` otherwise (emitting visible diagnostic on failure, never silently swallowing).
     - `present_on_space`: if the stand-in does not yet exist, creates it at off-screen `(-10000, -10000)` with `alphaValue = 0.0`, applies content/chrome, calls `orderFrontRegardless()`, calls `move_to_space(target_space)`, then sets `rect` and restores `alphaValue = 1.0`. If `move_to_space` fails, immediately retires the newly created window and returns `false`.
     - Never set `can_join_all_spaces = true` or `managed = true`.
3. **Daemon Stand-in Direct Reuse on Space Move**:
   - In `crates/spool-daemon/src/engine_host/space/membership.rs` (cross-Space `moves`) and `crates/spool-daemon/src/engine_host/standins/space.rs` (misplaced stand-in reconciliation):
     - When a window with an already-presented stand-in moves to `target_space` (`target_space != current_space`), attempt `self.standins.move_to_space(window_id, target_space)` first.
     - If it succeeds: keep the stand-in alive (do NOT `retire`), preserve its screenshot/chrome, and emit a bounded `Notice` diagnostic (`stand-in moved to target Space`).
     - If it fails: fall back cleanly to the existing `retire_standin_for_space_move` + `PendingRebuild` path.
4. **Tests & Real-Machine Registration**:
   - Deterministic unit/integration tests covering:
     - Cross-Space window move reuses stand-in when `move_to_space` returns `true` (zero `retire`, screenshot retained);
     - Cross-Space window move falls back to `retire` + `PendingRebuild` when `move_to_space` returns `false`;
     - Misplaced stand-in reconciliation tries `move_to_space` before `retire` + rebuild;
     - Platform/fake sequence test verifying zero-flash order (off-screen + `alpha=0` → `orderFront` → `move_to_space` → `setFrame` → `alpha=1`, and auto-`retire` on move failure).
   - Register `RM-STANDIN-SPACE-MOVE-001` bidirectionally in `docs/agents/real-machine-regression.md` and `scripts/real-machine-regression` (marked pending human acceptance, unchecked).

## Acceptance Criteria

- ADR-0024 updated; `can_join_all_spaces = false` preserved.
- `move_to_space` and `present_on_space` implemented with readback verification and fallback.
- Cross-Space window moves reuse existing stand-ins when `move_to_space` succeeds and fall back cleanly when it fails.
- All 7 deterministic verification gates pass (`cargo test --workspace`, `swift test --package-path .`, `./scripts/check`, `./scripts/test-fast`, `./scripts/test-contract`, `./scripts/test-e2e`, `./scripts/build`).
