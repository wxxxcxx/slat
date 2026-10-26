# Visible slivers are the only parking and edge-switching surface

Status: Accepted, 2026-10-26.

## Context

Spool can move tiled windows beyond a display's horizontal edge while keeping a
small native strip visible. That visible sliver already has deterministic
tiled stacking order based on distance from the focused column. Clicking a
covered sliver therefore targets the real native window that owns the visible
pixels, and ordinary focus/reveal can bring that window back on screen.

The former screen-edge input adapter intercepted left mouse down/up/drag before
the native window received them and translated those events into column or
stack navigation. That adapter conflicts with the sliver as the edge-switching
surface: it consumes the very click that should select the native window. The
same ordering means two edge interactions cannot both own the same pixels.

## Decision

1. **Parking and horizontal off-screen presence use a visible sliver only.**
   Spool does not hide, minimize, or order out a tiled window, and does not
   require SIP to be disabled. The visible sliver is the persistent native
   surface users can target.
2. **Parking changes presentation, not layout ownership.** `ParkedTile` and
   off-screen tiles remain members of their `LayoutStrip` column, stack, and tab
   structure. The sliver's native z-order determines which overlapping edge
   window receives a click; the tiled stacking policy preserves distance order
   and does not assign or rewrite normal window layer 0. A click on a sliver is
   an ordinary native focus/reveal request that scrolls the selected window back
   into view.
3. **Screen-edge input capture and configuration are fully removed.** There is
   no opt-in for the former behavior. Left mouse down/up/drag at every display
   edge are always forwarded as ordinary input events, and the native window
   receives the click first. Column, Stack, and Deck navigation belongs to
   explicit commands or keyboard bindings, never an implicit screen-edge input
   layer.
4. **Order-out is not a fallback.** The [order-out prototype](../research/order-out-probe-2026-10-26/README.md)
   returned CGError 1000 for foreign windows, so this decision adopts neither
   order-out, minimize/hide fallbacks, nor SIP injection. The prototype evidence
   remains unchanged as the record of that rejection.
5. **Adjacent policy is unchanged.** This decision does not change the Deck
   default (`enabled`) or the geometry semantics of `sliver_width` and
   `edge_padding`. It changes only which input path owns screen-edge clicks and
   makes the visible sliver the sole parking surface.

## Consequences

- Edge clicks are predictable native clicks: there is no hidden input layer
  competing with the window the user sees.
- Users navigate columns and stacks through explicit commands and key bindings.
- Parking remains observable, reversible, and independent of private
  WindowServer write permissions.
- Overlapping slivers rely on the maintained tiled stacking order; any future
  stacking change must preserve hit-test attribution at the visible edge.

## Related decisions

- [ADR 0017](0017-the-strip-is-a-scrollable-surface.md): the strip is a
  scrollable content surface.
- [ADR 0022](0022-columns-are-vertically-scrollable-content-surfaces.md):
  parking state does not alter column membership.
- [ADR 0024](0024-tiling-eligibility-floating-and-deck-commands.md): Deck
  navigation is command-driven.
