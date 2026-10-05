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

**The core range** is defined so the content never leaves the viewport empty.
For content width `W` and viewport width `V`:

* `W >= V`: `o in [-(W - V), 0]`. At either end the content exactly fills the
  viewport - last window's right edge against the viewport's right edge, or first
  window's left edge against its left edge - so the content covers the viewport at
  every offset in the range and **blank space cannot appear**.
* `W < V`: the content is narrower than the viewport and cannot cover it, so the
  range is `o in [0, V - W]`: the whole strip slides inside the viewport. (Written
  the other way the two bounds would cross, which is the same inversion as the
  oversized-column case below.)

**Every mode except `packed` adds an extra allowance** of up to `V - w` at each
end, where `w` is the window at that edge: the strip may then be scrolled until a
single window sits flush against the edge and the rest of the viewport is empty.
`center` halves that extra allowance.

**`packed` is the core range and nothing more.** It therefore never reveals blank
space while `W >= V` - the content always covers the viewport, so at least one
window is always on screen. This makes `packed` the *strictest* of the modes; the
others are the ones that relax the guarantee, by buying the extra allowance.
(Written once in this document as though `packed` gave up that guarantee: that was
backwards and is corrected here.)

**Fallback, AGREED:** when a column is wider than the viewport the two bounds
would otherwise cross. Each end is therefore defined as "that column fully visible
if it fits, and its inner edge flush against the viewport edge if it cannot".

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
restorations. The distinction between `Explicit` and `Automatic` requests
therefore has no remaining user, and the branch in `autocenter_window_on_focus`
built on it - the fork this session's failures kept landing on - goes away.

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
* **Delete `FocusRequestKind`'s `Explicit`/`Automatic` distinction** and the
  branch in `autocenter_window_on_focus` built on it.
* **Write ADR 0018** (the strip as a scrollable surface: the offset is the only
  state, the range is derived from the mode, two ways to write it) and mark the
  peek and continuity parts of ADR 0014, and the re-anchor rule of ADR 0017,
  superseded. Update `ARCHITECTURE.md`, `CONTEXT.md`, `CONFIGURATION.md` and the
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
6. ADR 0018 plus the documentation sync.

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
  window on platform hearsay; ADR 0017 records that attempt and its refutation.
  This model does not need to touch it: focus is only ever *read* here.
