# The strip as a scrollable surface

Status: organization of a grilling session, 2026-10-05. Decisions marked
**AGREED** are the user's answers; decisions marked **OPEN** are unresolved and
nothing may be built on them yet. Nothing in this document is implemented.

## The proposal, as the user stated it

1. **The strip is one surface.** Its width is the sum of its windows' widths plus
   the gaps between them. It is wider than the display whenever the columns do not
   fit.
2. **The strip scrolls inside the viewport.** The viewport is the active display's
   usable area.
3. **The scroll range comes from the position mode.** For `left`, `right` and
   `visible`, the range lets a window end up fully flush with an edge; for
   `center`, that extra allowance is halved; for `packed`, the range is the
   strip's own width.
4. **The peek goes away.** The mouse wheel genuinely scrolls the strip, and that
   scroll is state - not a temporary excursion that is restored on settle.
5. **Every movement is an edit to one value: the strip offset.**
6. **A focus change scrolls the strip into view** through one operation that takes
   a `PositionMode` and moves the strip so the window is in the visible area. A
   click on a window uses it.
7. **The user may scroll the focused window out of view** and it stays there.
8. **State records the offset only.**
9. **Display changes reset the offset**, because the new viewport has a different
   size and the old number means something else.

## The interface, as the user sketched it

Two ways to set the offset, the second built on the first:

1. **Set the value.** Raw, numeric; what scrolling uses.
2. **Bring a window into the viewport under a `PositionMode`.** Computes the
   offset that puts the window where the mode says, then calls (1).

A new window gets (2) applied; every window's position is then computed from the
offset. **Rendering reads the offset only** - the mode is an input to (2) and to
the range, not to render.

## Decisions

### 1. Writers and triggers - AGREED

Any **structural change** recomputes the offset: adding, removing or resizing a
column re-derives it by scrolling the focused window into view; the old offset is
not preserved. **Continuity - ADR 0014's compensation that keeps a focused window
still while columns shift underneath it - is therefore deleted**, and a column
width change moves the screen.

Any **observed focus change** calls scroll-into-view (decision 5).

A **mouse scroll** writes the offset directly, and only a structural change or a
focus change may overwrite it.

When nothing is focused, a structural change **clamps the offset into the range
and does nothing else** (decision 3).

### 2. The range - AGREED

The range is stated as two ends. For content width `W`, viewport width `V`, the
last column's width `w_last` and the first column's width `w_first`:

```
core_low, core_high = if W >= V { (V - W, 0) } else { (0, V - W) }
flush_low  = w_last - W      (last column's LEFT edge at the viewport's left)
flush_high = V - w_first     (first column's RIGHT edge at the viewport's right)
range = ( min(core_low, flush_low), max(core_high, flush_high) )
```

`packed` is the core only. `center` is each end moved halfway from its core end
toward its flush end. All other modes are the range above. The min/max keeps it
from ever inverting; for a single column wider than the viewport it yields
`(V - w, 0)`.

### 3. The anchor when nothing is focused - AGREED

Clamping the range is enough. Checked arithmetically against the live numbers:
content `W = 2227`, viewport `V = 1466`, last window 965, so the low bound is
`-(W-V)-(V-w_last) = -1262`; the stale offset that stranded the desktop was
`-1599`, outside the range, so it is clamped, and at that bound the last column
occupies `[0, 965]` of the viewport - fully visible. **The range itself rules out
"a sliver plus a screen of blank", which was the whole complaint.** No re-anchor
rule is needed, and my `StripReanchor` marker and its deferred system are to be
deleted rather than carried over.

A manual scroll may still park the strip anywhere, including on a sliver: that is
point 7, and it is deliberate.

### 4. What a focus change does - AGREED

A focus change calls scroll-into-view with the configured mode **always**:
`center`, `left` and `right` move the strip so the window sits at that anchor even
when it is already fully visible, and `visible` moves it only when it is not fully
visible. The consequence accepted with this: a manual scroll away from a window is
undone when that window is next focused.

### 5. Which focus changes count - AGREED

Any observed change of the focused window: a click, a keyboard focus change, a
newly focused window, a macOS focus notification, and Spool's own internal
restorations. The branch in `autocenter_window_on_focus` built on that distinction - the fork
this session's failures kept landing on - goes away. The enum itself stays: at
HEAD it also drives the focus policy's restoration veto and pending-follow
cancellation, which are out of scope here, so only the fork is removed.

### 6. Display changes - AGREED

Only strips whose viewport actually changed are treated as structurally changed:
their focused window is brought to place under the mode, and a strip with no focus
is clamped. Strips on untouched displays do not move.

### 7. Legacy machinery - AGREED (all seven)

* **Delete the peek**: `Scrolling::retained` and the restore-on-settle observer.
  A scroll is an edit to the offset and stays where the gesture left it.
* **Delete `StripReanchor`** and its deferred system.
* **Delete continuity** (`derive_strip_offset`'s compensation) and rewrite the
  test that pins "a close does not jump the survivor into view" to the new
  contract: after clamping, at least one column is fully visible.
* **Delete only the branch** in `autocenter_window_on_focus` built on
  `FocusRequestKind`'s `Explicit`/`Automatic` distinction. The enum, and the
  focus-policy behaviours it also drives (the restoration veto, pending-follow
  cancellation), stay.
* **Write ADR 0017** (the strip as a scrollable surface: the offset is the only
  state, the range is derived from the mode, two ways to write it) and mark the
  peek and continuity parts of ADR 0014 superseded. The removal ADR lived only in
  an unpushed commit that was dropped, so it is not restored and the new ADR takes
  the number 0017. Update `ARCHITECTURE.md`, `CONTEXT.md`, `CONFIGURATION.md` and the
  decision diagrams in `WINDOW_POLICY.md` in the same change.
* **`packed` survives** as the core range alone: no extra allowance, so no blank
  space while the content is at least as wide as the viewport, and at least one
  window always on screen. It is the strictest mode; the others relax that
  guarantee by adding the allowance.
* **Discard this session's uncommitted fix** (the mouse-release hand-off and the
  deferred re-anchor). It was built against the old model.
* **Delete the click-time deferral.** `MouseHeldMarker`'s "hold the strip still
  until the button comes up", and the five-second timeout that covers a release
  the daemon never sees, both go: a click's focus change brings the window to
  place immediately.

## Implementation outline - not started

Pending the confirmation below. In dependency order:

1. Drop the working tree's uncommitted work; drop the unpushed commit `7f12ce3`
   too, since its rule is superseded (it is not pushed, so nothing published is
   rewritten).
2. `PositionMode`: state the range (two bounds) as one pure function with unit
   tests, including the oversized-column fallback and `packed`.
3. The two writers: raw set, and scroll-into-view(entity, mode) built on it.
4. Wire the triggers: any observed focus change, any structural change, a mouse
   scroll, and a viewport change on the strips whose viewport changed.
5. Delete the legacy machinery listed in decision 7.
6. ADR 0017 plus the documentation sync.

## Settled during acceptance (2026-10-05)

The implementation raised five points the design did not cover; the reviewer
settled them as follows.

1. **`MouseHeldMarker` stays.** Its *strip-deferral* role is deleted - a click
   brings the window to place immediately - but the marker is also the native-drag
   signal `window_geometry` uses for drag adoption, so deleting it outright would
   regress that. Only the strip role went.
2. **A viewport change translates the offset before re-deriving it.** A pure
   origin shift (edge-padding reload, display moved) has to keep coordinates
   meaningful, so the offset follows the origin and is then re-derived against the
   new size, rather than being reset to the new origin.
3. **Focus-follows-mouse hover does not scroll.** Decision 5 lists a click, a
   keyboard focus change, a new window, a native notification and an internal
   restoration. Hover is not among them: the focus change a hover produces carries
   `FocusRequestSource::PointerHover` and `allows_reveal()` is `false` for it
   ([ADR 0039](../../adr/0039-one-focus-source.md)), so the strip does not chase
   the pointer. This note used to name `skip_reshuffle`, the flag that carried the
   same fact before the source existed.
4. **Two consequences the design implies, now pinned by tests:** an oversized
   focused column resized past the viewport sits with its right edge flush (the
   `visible` minimal-move rule), and a window resized partly off screen by a native
   drag is pulled back on screen by the structural re-derive.
5. **Gesture math is unchanged**: event displacement and inertial velocity each
   apply per frame, as under the old overlay, so a swipe covers the same distance.

## Found by the live stress test, and fixed (2026-10-05)

6. **Placement counts the projection's columns, not the strip's.** A retained but
   ordered-out column occupies no slot in the layout, so it must not occupy one in
   the arithmetic either. The live stress test caught the divergence: with five
   columns and an ordered-out one, focusing a partially visible window computed a
   target from the whole strip while the render used only the projection, so the
   focused window stayed partially off screen (Orca at x=-236 with 608 points of
   width, only 368 visible) and the two windows shifted by different deltas
   (+154 against +482) in the same step. Fixed by giving the focus path, the
   structural path and the gesture clamp one shared participation predicate, with a
   regression test: `explicit_focus_exposes_the_focused_window_past_an_ordered_out_column`
   (it fails at `min: -395, max: 5` without the gate and passes with it).
   Verified live on the same reproduction: the focused window now lands at x=4,
   fully on screen, native and internal agreeing.
7. **The range is measured in slot widths**, padding included - the same
   measurement the layout uses. Measuring it from window frames instead leaves the
   bounds a few points off (2 x padding per column), so a focused window could sit a
   few points out of view.

## Facts checked, not asked

* `PositionMode`: `Center`, `Left`, `Right`, `Visible` (default), `Packed`.
* The strip arithmetic accumulates column slot widths only. **There is no
  separate inter-column gap**, and none is to be introduced: the spacing is
  padding, and padding is already inside the slot.
  * A window's slot width is its native outer width plus `2 * padding`
    (`native_width_constraint`), so adjacent slots touch and the visible gap
    between two windows is the sum of their paddings.
  * On this machine `padding` (the display inset) is 4 on every side and the
    per-app rule `default_gap` sets each window's `horizontal_padding` to 4, so a
    native window sits 8 points from the display edge and two neighbours are 8
    points apart. The measured numbers agree: slot 1262 -> native 1254
    (1262 - 2*4), and layout x 4 -> native 8 (4 + 4).
  * So `W`, the strip width, is the sum of column slot **widths, padding
    included**. Nothing new is needed for "widths plus the gaps".
* The viewport is `ActiveDisplay::actual_bounds(&config)`.
* The display on this machine: one built-in display, 1470x956 points, scale 2.
* The focus policy keeps "no focus" as a meaningful state and refuses to focus a
  window on platform hearsay; this document and the five tests named in decision 4
record that attempt and its refutation.
  This model does not need to touch it: focus is only ever *read* here.
