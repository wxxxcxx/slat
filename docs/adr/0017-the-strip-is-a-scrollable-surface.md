# The strip is a scrollable surface

Status: proposed, 2026-10-05. This ADR records the decision settled in
[`wayfinding/scrollable-strip/model.md`](../wayfinding/scrollable-strip/model.md):
the strip is one surface scrolled inside the viewport, its offset is the only
state, the scroll range is derived from the position mode, and two writers change
the offset. It supersedes the **peek** and **continuity** rules of
[ADR 0014](0014-position-mode-and-strip-offset-state.md) and the
`autocenter_window_on_focus` fork on `FocusRequestKind`'s `Explicit`/`Automatic`
distinction that ADR 0014 introduced (the enum itself stays).

## Context

A Space's strip was scrolled by special cases rather than by scrolling. The
retained offset was a *resting place*: `Position` presented it, and a scroll was a
**peek** — the strip moved while the gesture ran and returned to the retained
offset when it ended, so the wheel could not leave the strip anywhere. A focus
change applied the `position_mode`, but only an "explicit" one; focus falling to a
survivor did not. A layout change preserved **continuity**: it adjusted the offset
so the focused window's screen position was unchanged, which is why the offset had
to be memory. And when a removal took the focused window away, something had to
re-anchor the strip so a column was still on screen.

Each rule was a separate answer to "where does the strip sit", and the position
mode was only one of them. Rendering read the mode too,
`render = f(layout, focus, offset, mode)`, so "where the mode puts the focused
window" and "where the strip actually is" were decided in two places.

The model document settles this by treating the strip as what it visibly is: one
surface, wider than the display whenever the columns do not fit, that scrolls
inside the viewport.

## Decision

**The strip is a scrollable surface. Its offset is the only state, every window's
position is computed from it, and the scroll range comes from the position mode.**

**The offset is the only state.** The strip's width is the sum of its columns'
slot widths — padding included, so there is no separate inter-column gap to
account for — and the viewport is the active display's usable area. The
`StripOffset` component holds how far that surface is scrolled; it is retained
state, because a scroll is an edit to it and must survive. Rendering computes every
window's position from the offset, so `render = f(layout, offset)`: **the mode is
not a render input.** The mode has exactly two jobs — it states the scroll range,
and it is the argument to scroll-into-view.

**The range is derived from the mode.** For content width `W`, viewport width
`V`, the last column's width `w_last` and the first column's width `w_first`:

```
core_low, core_high = if W >= V { (V - W, 0) } else { (0, V - W) }
flush_low  = w_last - W      (last column's LEFT edge at the viewport's left)
flush_high = V - w_first     (first column's RIGHT edge at the viewport's right)
range = ( min(core_low, flush_low), max(core_high, flush_high) )
```

`packed` is the core only; `center` is each end moved halfway from its core end
toward its flush end; all other modes use the range above. The min/max keeps it
from ever inverting — a single column wider than the viewport yields `(V - w, 0)`
rather than crossing bounds. So while `W >= V` the content covers the viewport at
every offset in the core, the flush ends place a single column's edge at the
viewport edge, and `packed` is the strictest mode, the others relaxing its
guarantee by buying the allowance. The range itself rules out a sliver next to a
screen of blank, so a removal never needs to re-anchor the strip: clamping the
offset into the range already keeps a column on screen.

**Two writers, the second built on the first.** A **raw set** writes the offset
directly; that is what a mouse scroll uses. **Scroll-into-view `(entity, mode)`**
computes the offset that puts the window where the mode says and calls the raw set.
Every movement is one of the two.

**Four triggers.**

- **Any observed focus change** — a click, a keyboard focus change, a newly focused
  window, a macOS focus notification, or Spool's own restoration — calls
  scroll-into-view with the configured mode. `center`, `left` and `right` place the
  window at that anchor even when it is already fully visible; `visible` moves the
  strip only when it is not. A manual scroll away from a window is therefore undone
  when that window is next focused. This removes only `autocenter_window_on_focus`'s
  fork on the `Explicit`/`Automatic` distinction; the enum and its other users — the
  focus policy's restoration veto and pending-follow cancellation — are left alone.
- **Any structural change** — a column added, removed or resized — re-derives the
  offset by scrolling the focused window into view; the old offset is not
  preserved, so there is **no continuity**. With nothing focused it clamps the
  offset into the range and does nothing else.
- **A mouse scroll** writes the offset directly and stays where the gesture left
  it; only a structural change or a focus change overwrites it. The peek, and the
  restore-on-settle it needed, are deleted.
- **A display change** treats only the strips whose viewport actually changed as
  structurally changed; strips on untouched displays do not move.

## Consequences

**Removed.** `Scrolling::retained` and the restore-on-settle observer (the peek);
`StripReanchor` and its deferred system (nothing re-anchors); `derive_strip_offset`'s
continuity compensation; the branch in `autocenter_window_on_focus` that forked on
`FocusRequestKind`'s `Explicit`/`Automatic` distinction (the enum itself and its
policy uses stay); `MouseHeldMarker`'s click-time deferral and its five-second
timeout — a click's focus change brings the window to place immediately.

**Behaviour that changes.**

- A mouse scroll is real state: the strip stays where the wheel left it, including
  parked on a sliver, and scrolling no longer springs back.
- A layout change moves the screen instead of holding the focused window still. The
  regression that pinned "a close does not jump the survivor into view" is rewritten
  to the new contract: after clamping, at least one column is fully visible.
- A window's mode position can be left by a manual scroll and is restored when that
  window is focused again.
- `packed` is now the strictest mode, not a mode that gives up a guarantee: it
  reveals no blank space while the content is at least as wide as the viewport.

**Unchanged.** The offset is still retained state and still an exception to
[ADR 0006](0006-declarative-state-driven-window-management.md): that ADR separates
accepted state from realization and does not require every displayed value to be
derived. Focus is only read here — the focus policy keeps "no focus" as a meaningful
state and refuses to focus a window on platform hearsay.
