# A position mode decides where the focused window sits; the strip offset is state

Status: **Superseded in part by [ADR 0017](0017-the-strip-is-a-scrollable-surface.md)**
(2026-10-05). What stays true is that one global `position_mode` names where the
focused window sits, and that a Space's strip offset is retained state rather than
a value derived from the layout. What is withdrawn: the **peek** — a scroll is no
longer restored on settle, it writes the offset and stays; **continuity** — a
layout change no longer compensates the offset to hold the focused window still,
it re-derives the offset by scrolling the focused window into view and clamps when
nothing is focused; and the branch in `autocenter_window_on_focus` that forked on
the `FocusRequestKind` `Explicit`/`Automatic` distinction, because any observed
focus change now applies the mode — the enum itself and its other policy uses
stay. The mode also stops being a render input:
rendering reads the retained offset alone, `render = f(layout, offset)`.

Originally: Accepted and implemented, 2026-10-02. This ADR replaces the
`auto_center` and `window_hidden_ratio` options with one `position_mode` choice,
and makes a Space's strip offset explicit retained state. It supersedes the
direction of commit `6b97670` (`derive_strip_offset`) while keeping the defect
that commit fixed.

## Context

Where a Space's strip sits on its display is decided today by four systems that
each act on their own trigger, and `auto_center` is one boolean that turns two of
them on together:

| Writer | Rule it silently applies |
| --- | --- |
| `focus.rs` `autocenter_window_on_focus` | `auto_center` on → the focused column is centered on a focus change |
| `scroll.rs` `apply_snap_force` | `auto_center` on → a released scroll is drawn to the *nearest* column center, which need not be the focused one — the focused window can be left off-screen |
| `layout.rs` `ensure_visible_in_strip` | scroll the minimum that exposes the focused window |
| `layout.rs` `derive_strip_offset`, `reshuffle_layout_strip` | bounded layout: pin the outermost columns to the display edges |

A user therefore cannot ask for "keep the focused window visible and otherwise
leave it alone" without switching off both the centered placement and the scroll
settling, and inheriting the edge invariant instead. The requested behaviour —
one global preference naming where the focused window sits — has no
representation. `window_hidden_ratio` overlaps the same ground: it already means
"how much of a window may be hidden before a focus change forces it into view",
which is one of the modes below.

## Decision

**One global `position_mode`, replacing `auto_center` and `window_hidden_ratio`.**
The mode decides what a **user-initiated focus change** writes:

- **Fixed** (`center`, `left`, `right`) — the focused window is placed at that
  screen position.
- **Visible** (default) — the strip moves only if the focused window is not
  already fully on screen, and then by the least amount that makes it so.
- **Packed** — the focused window is placed so the layout wastes as little screen
  as it can: it is pushed toward the side on which it has no neighbours, as far
  as the display edge, which gathers any empty space on the opposite side; when
  it has neighbours on both sides it is centered.

**A Space's strip offset is explicit retained state**, and rendering stays a pure
function of state — the offset is one of its inputs rather than something
re-derived from the layout:

    render = f(layout, focus, offset, mode)

Exactly three things write the offset:

| Trigger | Rule |
| --- | --- |
| user-initiated focus change (`FocusRequestKind::Explicit`) | the mode's position above |
| layout change (columns added, removed or resized) | **continuity**: adjust the offset so the focused window's screen position does not change |
| a scroll gesture | none — see below |

**A scroll is a peek.** While the gesture runs the strip moves freely, which
`apply_snap_force` already permits by standing down while `is_user_swiping`. When
the gesture ends the strip returns to the retained offset. Scrolling therefore
never changes what a Space's offset is.

## Considered options

**Re-deriving the offset from Layout State** (the direction of `6b97670`, and
what [ADR 0006](0006-declarative-state-driven-window-management.md) implies) was
rejected, and the obstruction is not a preference:

> Two columns of 512 on a 1024 display. Closing the left one leaves the surviving
> column at layout x 0 — a Layout State bit-for-bit identical to the one where
> that window never existed. Any function of Layout State renders the two
> identically, so it cannot leave the survivor where it was.

The information that distinguishes them is destroyed the moment the column is
removed. Not moving a window when its neighbour closes *is* continuity, and
continuity needs memory. The choice is between retaining the offset and not
offering the behaviour.

**Making Fixed an invariant that holds at all times** ("the strip returns to the
fixed position whenever it drifts") was rejected because it removes scrolling
entirely: if the focused window must always be at one screen position, that
position is a function of the focus alone, so a scroll can have no lasting
effect. The mode governs focus changes instead, which is also what the
`auto_center` documentation always said — "when switching focus".

**Remembering only a coarse anchor side** (Left/Right per Space) was rejected as
a false economy: it still adds state, and it cannot answer the symmetric case —
three equal columns, closing the middle — because layout columns are contiguous
and the two survivors cannot both keep their screen position.

## Consequences

**No mode jumps when a column is removed**, including the mode whose rule is a
fixed screen position. Continuity belongs to no mode and applies to all of them;
what the mode controls is the *next* user-initiated focus change.

**The focused window may sit away from its mode's position after a layout
change**, until the next user-initiated focus change. This is deliberate — the
alternative is that every window on screen moves whenever one closes.

**`FocusRequestKind` carries the distinction.** A focus change the user asked for
applies the mode; focus falling to a survivor because the focused window was
destroyed is continuity, as is any other automatic restoration.

**This is a deliberate exception to ADR 0006, not a drift from it.** That ADR
separates accepted state from realization; it does not say every displayed value
is derived. A strip offset is retained for the same reason focus memory is.

**The vocabulary grows by one retained item.** `docs/CONTEXT.md` lists what
Retained State holds; the strip offset joins that list, so a later reader does
not "fix" it into a derivation and silently delete continuity.

**A committed change must be reworked, not kept.** `derive_strip_offset` and its
regression `closing_the_overflowing_column_brings_the_survivor_back_on_screen`
correct the offset whenever the content no longer permits it, and pin it to the
left edge once the columns fit — which is exactly the jump continuity forbids.
The reported defect is still fixed, by continuity; the regression keeps its value
and changes its mechanism.
