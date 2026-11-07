# 0040. Height projection membership has one entry, and one named wider bound

- Status: Accepted
- Date: 2026-10-27
- Implements A6 in
  [rule-redundancy-audit-2026-10-27](../reviews/rule-redundancy-audit-2026-10-27.md).
  It keeps every rule
  [0022](0022-columns-are-vertically-scrollable-content-surfaces.md),
  [0035](0035-one-reveal-one-target.md),
  [0036](0036-active-visible-space-gates-reveal.md) and
  [0037](0037-one-reveal-request-one-target-one-writer.md) established: a column's
  content height is still layout-derived, a vertical reveal target still comes
  from the column projection, and one reveal still writes one target through one
  clamped writer. It changes no Stack/Column Tabs presentation, no height
  policy, no parking rule, and no focus source.

## Context

A column's content height decides its `max_scroll`, which decides every vertical
reveal target. Eight call sites supplied their own membership filter to
`LayoutStrip::effective_stack_heights_for`:

| Call site | Filter |
| --- | --- |
| `scroll::reveal_focused_window` | `participants.contains(e) && windows.target_frame(e).is_some()` |
| `scroll::scroll_column_under_cursor` | the same expression |
| `scroll::focus_after_column_scroll` | the same expression |
| `scroll::column_scrolling_timeout` | the same expression |
| `layout::scroll_strip_after_layout_change` | the same expression |
| `layout::reshuffle_layout_strip` | the same expression |
| `layout::ensure_focused_column_visible` | **wider**: `windows.get(e).is_some()` |
| `layout::clamp_column_scroll_offsets` | **wider**: `windows.get(e).is_some()` |

Six copies of one expression and two answers of another meant one column could
report two content heights, therefore two `max_scroll` bounds, therefore two
vertical targets for one intent — the same defect ADR 0035 fixed on the
horizontal axis. The two answers differ on facts that already exist:

- `participants.contains` excludes a window pending native Space reassignment
  (`WindowSpaceReassignmentPending`) and one confirmed ordered out; a retained
  strip slot alone is not membership in the projection.
- `windows.target_frame` requires a locatable frame; a participant with no
  positive extent has no slot to contribute.
- `windows.get(entity).is_some()` says only "Spool tracks a live window here".
  It stays true for a frozen member and for one whose frame is not locatable
  yet, so it is a different question, not a stricter or looser answer to the
  same one.

The wider reading was not gratuitous: it was introduced with the
detach/reattach tests, which assert that a valid per-column offset survives its
display disappearing. When a handover is under way every member is frozen, the
published set is *empty*, and a clamp against it writes `0` — an offset nothing
re-derives afterwards. So the two answers are two questions, and the audit's
open question 5 ("which membership is right?") is answered by separating them
rather than by picking one.

## Decision

**One entry answers "does this member reserve projected height?", and the one
caller that must stay wider says so by naming a membership.**

`ecs::params::LayoutPlacement::height_eligible(entity)` is that entry;
`height_member(entity, membership)` is its single implementation. The two facts
above live there once. `LayoutPlacement` already pairs the `Windows` reads with
`LayoutParticipants`, so no new marker, resource, or system parameter was
needed.

### 1. Two memberships, named, with opposite jobs

`HeightMembership` has exactly two variants:

- **`Published`** — a layout participant with a locatable target frame.
  `height_eligible` is this variant. Everything that derives a vertical
  *target* asks it: confirmed-focus reveal, command reveal, structural reveal,
  reshuffle, wheel gesture, and the focus-inheritance pass at the end of a
  column gesture.
- **`Retained`** — every member Spool still tracks in the column: a participant
  *or* a live window row. Only a confirmed ordered-out member is excluded. The
  clamp of a stored offset asks it, and nothing else does.

The rule the pair states is: **a target may only be aimed at what is projected
now; a bound must not shrink because evidence is missing.** `Published ⊆
Retained` always, so the clamp can never bound tighter than the target set: with
every fact present the two memberships are the same set and every path agrees
exactly, and with a fact missing the clamp may keep an offset a target would
never aim at.

### 2. What did not change

`effective_stack_heights_for` still takes a filter; it gained no mode of its own,
so gesture participation (`window_geometry::height_adoption_blocked`,
`adopt_external_height`), readback alignment (`reconcile`), Column Tabs
selection (`tabs_runtime`) and the inspection surface keep their own eligibility
rules, which answer different questions (who may donate height, who may be a
Tabs participant, what a diagnostic reports). `Tiling`, `Floating`, the Tabs
permit, the focus source and the parking rule are untouched.

## Consequences

- Eight filters become one entry; six verbatim copies become one line each, and
  the two wider reads name the reason they are wider. A future caller cannot
  invent a ninth reading without editing `height_member`.
- One column now reports one content height for every target path. A reveal, a
  focus change and a wheel gesture agree on `max_scroll` by construction.
- A retained offset survives a handover even when every member is frozen. This
  is the behaviour the detach/reattach tests already required; the failed
  candidate design that read the published membership in the clamp turned
  `offset 29` into `0` on reattach, which is why the wider variant exists and is
  named.
- `ensure_focused_column_visible` and `clamp_column_scroll_offsets` now take
  `LayoutPlacement` instead of `Windows`, because the membership needs both
  reads. Their `Windows::get` presence gate stays where it is: "does Spool track
  a live window here" is a precondition, not the membership question.
- The membership rule is pinned by `src/tests/height_membership.rs`: the four
  fixtures (frozen membership, withheld target frame, ordinary member, vanished
  window), one content height across the direct projection / clamp / focus
  reveal / command reveal, the retained-bound clause, one target per published
  layout, and a source assertion that the old expressions have no second home.

## Alternatives

- **Use `Published` in the clamp too (one membership everywhere)**: rejected.
  It is the design that failed first: during a handover the published set is
  empty, `max_scroll` is `0`, and the clamp destroys a stored offset that the
  runtime never re-derives. The existing detach/reattach test states the
  requirement in its own words ("a valid viewport-relative offset must survive
  display detach and reattach").
- **Keep two anonymous closures and document the difference**: rejected. That is
  the state the audit found, and an anonymous closure cannot be cited, counted,
  or asked which question it answers.
- **Skip the clamp whenever the published projection is incomplete**: considered
  and folded into `Retained`. It has the same effect in the handover case but
  gives up the clamp entirely for a partial freeze, where `Retained` still
  bounds the offset by the widest set the retained members justify.
- **Make the clamp read `Published` and restore the offset from a remembered
  value when the freeze clears**: rejected. It adds a second offset store to
  protect an offset that one wider bound already protects.
