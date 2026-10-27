# 0035. One visual animation, one final target

- Status: Accepted
- Date: 2026-10-27
- Narrows the triggers in
  [0017](0017-the-strip-is-a-scrollable-surface.md): an observed focus change and
  a structural change are still the two things that move the strip, but the frame
  a Space becomes active is not a structural reveal frame, and a reveal target may
  only be read from the columns the render has published. It changes no animation
  parameter, no position-mode semantics, no Stack/Tabs presentation, and no
  window-insertion rule. The third target, the one a focus change on a hidden
  Space writes, is removed by [0036](0036-active-visible-space-gates-reveal.md).

## Context

Returning to a Space and revealing its third column animated twice: the strip
travelled to where the column was, then moved again. The first reading was "some
pass writes the offset every frame". That reading is wrong, and the code already
rules it out:

- the offset has one state (`StripOffset`) and one writer
  (`SpawnCommandsExt::set_strip_offset`);
- every writer gates on the value it would write, so re-writing the same target is
  a no-op (`scroll_into_view` compares against the retained offset, not against a
  mid-animation `Position`);
- the animator (`animate_entities`) only moves `Position` toward the marker's
  origin, so it cannot restart itself.

A second animation therefore means a **second, different target**. Two structural
states produced one for the same intent:

1. **The activation frame.** `reconcile_native_spaces` inserts
   `ActiveWorkspaceMarker` on the arriving strip and the Space's structure changes
   in the same tick. `scroll_strip_after_layout_change` then revealed using the
   focus projected from the *previous* tick — usually still a window of the Space
   that was just left — or, when that focus belongs to no column of this strip,
   clamped the offset into a range that the arrival itself was still changing.
   `reshuffle_layout_strip` and `ensure_visible_in_strip` already stood down on a
   newly active strip; this pass did not.
2. **An unpublished column.** `relative_positions_with_observed` publishes no
   frame for a column whose width intent does not resolve, but
   `column_positions_with_observed` still placed that column using its observed
   frame width so later columns keep a real x coordinate and the scroll range stays
   close to the truth. A reveal read the second projection, so it could aim at an
   x coordinate no one had published, and the first ready width — a native size
   declaration can arrive seconds after an arrival — moved it.

Neither is a timing problem. Filtering writes behind a time window would have left
both wrong states in place and only hidden the second target.

## Decision

**One visual animation corresponds to one final target. A target may only be
derived from inputs that have settled, and the activation frame is never the frame
that writes one.**

### 1. The activation frame writes nothing

`scroll_strip_after_layout_change` skips a strip whose `ActiveWorkspaceMarker` is
newer than that system's last run, using the same `Ref::is_added()` test, in the
same place in the chain, as `reshuffle_layout_strip` and
`ensure_visible_in_strip`. It does not reveal and it does not clamp: the arrival's
handover state is not an input any of them may act on.

### 2. A reveal target comes from the published projection

`LayoutStrip::published_column_positions` is
`column_positions_with_observed` truncated at the first column the render
withholds. A reveal (`scroll_into_view`) takes its placement from it and abstains
when the focused window's column is not in it, leaving the offset untouched.

The **scroll range** keeps reading the wider anchored projection. A bound is not a
target: the fallback width only limits where the strip may rest, and deriving the
bound from the withheld prefix would clamp the strip inward while the render still
shows the withheld columns — a spurious move followed by a correction, which is
the failure this ADR exists to remove.

### 3. The confirmed focus owns the final target

The arrival's one reveal is the one `autocenter_window_on_focus` performs in
`PostUpdate`, after `project_confirmed_focus` has written the focus the arrival
actually settled on. It is `Added<FocusedMarker>`-gated, so it runs once per
confirmed focus, and its target is now the published one, so the ready width does
not move it again. When a width lands later, the strip is structurally changed and
the structural pass re-derives — the same target, or a genuine new one; the write
gate makes the repeat a no-op.

## Consequences

- The two owners stop disagreeing. Update's structural pass acts only on settled
  structure, and `PostUpdate`'s focus pass acts only on confirmed focus, so a
  handover cannot produce two targets for one intent.
- Nothing is masked. If a third provisional target exists, it will be visible as a
  second animation rather than absorbed by a time window, which keeps the failure
  diagnosable.
- A reveal can be **deferred**: while a column's width is unresolved, a focus
  change moves nothing, and the move happens when the width lands. On a Space
  return that is the intended behaviour — the strip stops where it was until
  there is a position to animate to.
- The published projection is stricter than the anchored one, so a strip whose
  widths never resolve never reveals. That is bounded by the same evidence the
  render already depends on: an unresolved width is also a column the render does
  not publish, so the desktop is already holding that window at its own frame.
- A blocked *later* column does not stop a reveal of an earlier focused column:
  the truncation stops the projection, and every published column before that
  point is exact.

## Alternatives

- **Debounce or a minimum target delta**: rejected. It preserves "write a target
  from unsettled input" and hides the second target instead of removing it; the
  bug returns as soon as the two targets are further apart than the threshold.
- **One global reveal owner with an explicit `RevealRequest` state** (deriving
  every writer down to a request): the right end state, but it rewrites the focus
  coordinator and the layout chain, and the two口径 fixes above remove the two
  targets that actually exist today. Deferred, not rejected.
- **Suppress the Space-activation focus restoration**: not needed by the tests
  here. The restoration path already declines when native focus names a member of
  the arriving Space, and the handover frame no longer writes anything, so no test
  produced a second target from it. If a captured trace shows one, the narrow
  suppression belongs here as a follow-up, not as part of this change.
- **Freeze the offset for a few frames after an activation**: rejected for the
  same reason as debounce, and it would also swallow a legitimate gesture in that
  window.
