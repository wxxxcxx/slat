# Native fullscreen is a window fact, not a temporary Space

Status: accepted, 2026-10-04. This ADR replaces the temporary-Space design with a
window-level fact and closes ticket
[07](../wayfinding/geometry-projection/issues/07-unify-fullscreen-with-floating.md).

## Context

When macOS moved a window into a fullscreen Space, Spool gave it a temporary
`LayoutStrip`: `reconcile_fullscreen_spaces` removed the member from its source
strip, rebuilt the fullscreen Space's strip as `LayoutStrip::fullscreen(space,
window)` (one `Column::Fullscreen`), and put `NativeFullscreenMarker {
layout_strip, workspace_id, index }` on that strip so the exit path could put the
window back. On exit the strip's destruction was the trigger: `rehome_pending_
workspace` recognised it by the marker, pulled the window out, and re-armed
ordinary admission. The pre-fullscreen column width travelled on the window as
`FullscreenReturnWidth`, and west focus read the marker to jump back to the
source strip's last column.

That shape carried two jobs at once: it named *which Space is a fullscreen one*
(already a system fact, `NativeTopology::is_fullscreen`) and it remembered
*where the window came from*. Everything else that had to treat a fullscreen
window specially inferred it from the strip's shape — eight call sites plus the
marker's own readers — so a fact about one window was encoded in a per-Space
data structure. Investigation before this change (`07`, coupling 4) established
that the destruction path's fullscreen branch did nothing except return the
window, and that the marker gate was the only thing keeping the branch from
hijacking ordinary Space rehoming. The gate had to stay; the shape did not.

Meanwhile floating and minimized windows already had one shape: leave the layout,
let the platform own the geometry, and come back through ordinary admission.

## Decision

**A window that macOS took into a fullscreen Space carries one window-level
marker and belongs to no strip. Leaving and returning are the same two moves as
floating and minimizing.**

- `NativeFullscreen` is a window component. It is set when the system reports the
  window's unique Space as a fullscreen Space, and it is the only thing that
  suppresses placement and geometry writes for that window. No strip shape is
  read to decide it.
- Entering removes the window from every strip and clears its transient motion
  intents. No temporary Space or strip is created; the Space's own strip stays
  empty.
- Returning is one transition through the ordinary admission transaction
  (`WindowDefaultsPending`, then `apply_window_defaults` /
  `apply_window_positions`). The saved pre-fullscreen column and index are not
  restored: placement follows the configured policy, as it does for any new
  window.
- The exit adopts the rectangle macOS restored into `PresentedWindowFrame`
  *before* the frame that writes, so the exit animates from the restored
  rectangle rather than the stale fullscreen frame. A fieldless
  `FullscreenReturn` marks the one admission that is an exit, and only that path
  reads the restored frame's width for the new column, as an absolute value.
- Focus inside a fullscreen window does not respond: `focus_from_native_
  fullscreen` is gone, and west is a no-op there.
- `DeclaredSpace.observed` is retained across a round whose read was unavailable
  or ambiguous. Both the Bar's floating lane and the public read models place a
  float or a fullscreen window from that retained declaration, so a transient
  membership-scan failure no longer drops the window from a Space (the previous
  fail-closed scan made the fullscreen icon flicker). Float order within a Space
  is the tracked-window order, which the scan does not influence.

## Consequences

**Removed.** `NativeFullscreenMarker`, `FullscreenReturnWidth`,
`Column::Fullscreen`, `LayoutStrip::fullscreen`, `LayoutStrip::is_fullscreen`,
`FullscreenReturnWidth`'s capture on entry, `focus_from_native_fullscreen`, and
the destruction path's fullscreen branch. The eight shape checks now read
`NativeFullscreen` or the system topology.

**Kept.** `ColumnKind::Fullscreen` (and `SpaceKind::Fullscreen`) remain in the
shared wire types: an external consumer still compiles and still sees a
fullscreen Space and a fullscreen badge. `FullscreenDefaultsDeferred` still keeps
a startup window's physical fullscreen frame out of tiled geometry.

**Behaviour that changes.**

- A fullscreen window is in no strip for the transition, so it is briefly absent
  from the tiling projection until admission re-inserts it. The Bar still draws
  it, from the retained declaration.
- The column a returning window lands in takes the restored frame's width as an
  absolute value, not the pre-fullscreen width and not a ratio.
- West focus on a fullscreen window does nothing instead of jumping to the source
  strip's last column.

## Alternatives

- **Keep the temporary strip and only remove the marker's extra jobs**: rejected
  — the strip shape would still be the fact, and every consumer would still infer
  a window property from a per-Space structure.
- **Retain the pre-fullscreen width and index on the window** (the old
  `FullscreenReturnWidth` plus a saved index): rejected by the user's decision —
  width is a number taken from the restored frame, and placement is ordinary
  admission, which may not reuse the saved slot.
- **Read the frame width on every admission**: rejected — only the exit
  transition means "return to the width macOS restored"; ordinary placement still
  follows the configured policy.
