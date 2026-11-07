# Columns are vertically scrollable content surfaces

Status: Accepted, 2026-10-24. The clickable-edge paragraph below is superseded
by [ADR 0025](0025-visible-sliver-parking.md).

## Context

A stack currently has to fit all of its items inside one display-height
viewport. Native minimum heights break that invariant: a valid stack can require
more vertical space than the display offers even though every window accepts its
own frame. Treating that case as infeasible, or squeezing below a native minimum,
would make layout depend on an avoidable presentation limitation.

The horizontal strip already separates content from viewport: column widths form
a content surface, and `StripOffset` selects the visible part. Columns need the
same distinction vertically.

## Decision

**Each column is a vertically scrollable content surface. Its item heights and
content height are layout-derived; its viewport and vertical offset are
presentation state.**

- A stack item's requested height comes from the column's `HeightPolicy`.
- Native minimum and maximum heights constrain that request but never rewrite
  the authored intent.
- The sum of effective item heights is the column's content height. It may be
  smaller or larger than the viewport.
- The vertical offset is clamped to the content overflow and is changed by
  scroll-into-view. Manual scrolling is a separate input writer.
- The horizontal `StripOffset` remains global to the strip; vertical offsets are
  per column.
- A valid per-column offset is presentation state of its Display/Space pair and
  survives that Display disappearing and reconnecting. The new viewport clamps
  it after reattachment; reattachment does not reset an in-range offset.

## Focus continuity and input

A manual column scroll owns that column's offset for the duration of the
gesture. Automatic scroll-into-view yields while the gesture is active, so focus
cannot pull the viewport back under the pointer.

When the focused item is completely outside the target viewport, focus moves to
the nearest visible item in the scroll direction. A downward offset increase
selects the next item below; an upward decrease selects the previous item above.
An item that remains partially visible keeps focus. Tab groups count as one
stack item.

An explicit reveal and a structural layout change that can move the focused item
out of its column both use the same scroll-into-view writer. A reveal covers the
horizontal strip and the focused column in one command batch. `Center` is the one
position mode with a distinct vertical meaning; `Visible`, `Left`, `Right` and
`Packed` all reduce to the smallest vertical move that exposes the item. If the
focused item is already fully visible, neither axis moves. In particular, making
an already-focused item join an existing stack scrolls to that item instead of
waiting for another native focus event.

Parking uses a visible native sliver, never an input adapter layered over the
screen edge. A click on that sliver goes to the native window and enters the
ordinary focus/reveal path; it does not own layout state or native window
identity. Parking state is local to a display's strip and Native Space; no
display acts as another display's layout owner or identity source.

## Balance and custom height policies

`Balanced` is the default for a newly formed column. It tries to give every
independent stack item the same height. A common equal height is feasible exactly
when `max(item floors) <= min(item ceilings)`. The common height is clamped up to
the largest floor and down to the smallest ceiling; the resulting content height
may exceed the viewport.

If no common equal height exists, the solver falls back to a bounded allocation.
It preserves every floor and ceiling and reports that balance is constrained
rather than squeezing a window or declaring the whole column invalid.

A user height edit or explicit opt-out changes the column to `Custom`. Custom
preserves authored height shares across structural changes. `Equalize` returns the
column to `Balanced`. Native observations never change the policy or authored
shares. External resize adoption redistributes against content height rather than
the viewport, so an item remains editable even when native floors have already
made the column taller than the display.

## Maximum constraints

Maximum constraints may leave unused viewport space. Layout never expands a
window past its ceiling just to fill the display. A column whose feasible content
is shorter than the viewport has no vertical scroll range; placement of the
remaining slack is a presentation choice and must not alter item heights.

## Relationship to existing decisions

- [ADR 0006](0006-declarative-state-driven-window-management.md): content
  extents and policies are desired state; native writes are effects; observations
  constrain realization.
- [ADR 0007](0007-explicit-intent-ownership-and-realization.md): floors and
  ceilings derive effective heights without replacing height intent.
- [ADR 0011](0011-realization-outcomes-and-alignment.md): readback still decides
  whether a requested frame was realized.
- [ADR 0017](0017-the-strip-is-a-scrollable-surface.md): horizontal strip
  scrolling is unchanged; vertical scrolling uses the same content-versus-offset
  separation per column.

Ordinary new-window admission keeps the core stability rule: a new window joins
as a new column and does not resize existing columns. Rebalancing applies only
when an item explicitly enters an existing stack or the user requests equalize.
Native tab changes do not create stack items and do not rebalance a column.
