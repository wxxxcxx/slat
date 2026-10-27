# 0030. One `IntentTicket` names the edit a frame write is bound to

- Status: Accepted
- Date: 2026-10-27
- Implements C2 of [the architecture refactor review](../reviews/architecture-refactor-review-2026-10-26.md).
  Preserves the outcome rules of [0011](0011-realization-outcomes-and-alignment.md)
  exactly; it changes how the question is *expressed*, not what it decides.

## Context

ADR 0011's alignment gate asks one question: is this frame round still bound to
the edit it was issued for, with the same resolution? Three places answered that
question, each with its own copy of the same facts:

- `src/ecs/reconcile.rs` held
  `type FrameIntent = (ColumnId, u64, u64, u64, u64, i32)` — column id, width
  revision, structure revision, column height revision, item revision, resolved
  width slot. It was built from a positional literal and read by index:
  `previous.5 != current.5` for the width gate, `previous.4 != current.4` for the
  item height gate.
- `src/ecs/window_geometry.rs` held
  `GeometryContext { column, intent_revision, structure_revision,
  height_revision, height_viewport, height_participants, effective_height,
  target, effective_width, configuration_tick }`, and `capture()` read those six
  facts out of the strip a second time.
- `src/ecs/systems.rs` built the same tuple literal again, at a second bind site.

Two of those `u64`s sat adjacent and had the same type. Swapping the column
height revision and the item revision compiles without a word, and the
consequence is precisely what ADR 0011 forbids: one window's unanswered edit
answering for another, or a column-level edit being treated as an item-level one.
The same concept also had two models, so adding a dimension — the resolved height
slot, for instance — meant changing both consumers in step.

## Decision

### 1. `LayoutStrip` is the one producer, and the value is named

`src/ecs/layout.rs` defines `IntentTicket`. Every field is named:

| Field | Fact |
| --- | --- |
| `column` | the `ColumnId` the edit belongs to |
| `structure` | `LayoutStrip::structure_revision` |
| `width` | the column's authored width revision (`ColumnState::intent_revision`) |
| `height` | the column's height revision (`ColumnState::height_revision`) |
| `item` | the logical `StackItemId` the window belongs to |
| `item_height` | that item's own revision (`WindowItem::height_intent_revision`) |
| `width_slot` | the width slot the edit resolves to today, or `None` when it resolves to nothing |
| `height_slot` | the height slot the edit resolves to, with the cohort it was projected over, or `None` when the caller did not ask for the projection |

Two constructors, and no other:

- `LayoutStrip::intent_ticket(entity) -> Option<IntentTicket>` — the edit
  identity plus the resolved width slot. It performs no height projection, so it
  answers for every window in the strip, including one whose height cannot be
  projected at all. `reconcile.rs` uses this one.
- `LayoutStrip::projected_intent_ticket(entity, eligible) -> Option<IntentTicket>`
  — the same ticket with `height_slot` filled in from one
  `effective_stack_heights_for` call. `None` when either dimension cannot be
  projected, because a slot that does not exist is not evidence a gesture may
  commit against. `window_geometry.rs` uses this one.

`width_slot` replaces the old `-1` sentinel with `None`, so "not projectable" is
a case the type can express.

### 2. The two gates are named methods on the value

`reconcile.rs` no longer reads a position. `WindowStateSync::field_changed` takes
a predicate over two `&IntentTicket`s and the two callers name their question:

- `IntentTicket::resolves_a_newer_width_than` — same column and a different
  resolved width slot. This is the width alignment gate: it compares the slot, not
  the revision, so a viewport change that re-resolves the same edit counts as an
  edit, exactly as ADR 0011's 2026-10-06 revision requires.
- `IntentTicket::edits_a_newer_item_height_than` — same column and a different
  item height revision. This is the height alignment gate, and it can only ever
  read the item's own revision.
- `IntentTicket::newer_than` — same column and a different ticket at all, which
  is the shared precondition both gates state before their own field.

Behaviour is unchanged. `newer_than` is implied by either field differing, so
`newer_than && field differs` is the same predicate as the old
`previous.column == current.column && previous.field != current.field`, which is
why this is a type change and not a policy change: `cargo test -p spool` passes
without touching the 93 `window_state_sync` behaviour tests.

### 3. `GeometryContext` is the ticket plus what the edit cannot carry

```rust
pub(crate) struct GeometryContext {
    ticket: IntentTicket,
    target: IRect,
    configuration_tick: u32,
}
```

`capture()` is one call to `projected_intent_ticket`. The six revisions, the
effective width slot, the effective height slot, the height viewport and the
height participant cohort are all inside the ticket, so they are read from the
strip exactly once and cannot disagree with each other.

`target` and `configuration_tick` stay outside the ticket because they are not
part of the edit: the target is the frame the gesture was captured against, and
the configuration tick is which configuration produced the projection. Both still
reject a stale candidate.

### 4. `WindowStateSync.last_bound_intent` stays outside the round

The map continues to hold the ticket each entity's *previous* bind carried, so a
round that is dropped and rebuilt — startup defaults, a Space reassignment — still
recognizes an unanswered edit as new. `FrameConvergence` stops being `Copy`
because a ticket carries the height cohort; the two places that used to copy it
now clone it, and a reconcile ticket's clone allocates nothing because its
`height_slot` is `None`.

### 5. Revisions stay independent

`width`, `height` and `item_height` remain three separate fields with three
separate advance rules. A column height edit moves `height` for every member of
the column and moves no `item_height`, so a sibling is never aligned as if the
edit were its own. `width_slot` and `height_slot` remain independent per-axis
resolutions.

## Consequences

- Two adjacent revisions can no longer be transposed. The old positional literal
  is gone from both bind sites; constructors live in `layout.rs` only.
- `capture()` dropped six strip reads (`index_of`, `column_state`,
  `height_state`, `effective_column_width`, `effective_stack_heights_for` and
  `height_viewport` are now one call each inside the constructors), and the
  comment on `FrameIntent`'s `-1` sentinel is now `None`.
- The two bind sites (`reconcile.rs`, `systems.rs`) lose their duplicated
  revision-and-slot assembly; each is now one `strip.intent_ticket(entity)` call.
- Cost: a `GeometryContext` clone carries a `Vec<StackItemId>` for the height
  cohort, exactly as before the change (it used to sit directly in the struct).
  A reconcile ticket carries no cohort, so its `FrameConvergence` clones do not
  allocate.
- Deliberately **not** merged: `Desired`/`Presented`/`Observed` frames, the
  orthogonal marker components, and the three Column Tabs counters. C6 (a Tabs
  epoch) is untouched.

## Verification

- `src/ecs/layout.rs`:
  - `an_intent_ticket_carries_the_facts_the_strip_owns` — every field is the
    fact the strip owns, and the projected ticket is the same edit as the
    identity ticket rather than a second reading.
  - `each_revision_answers_its_own_question` — a structural edit, a column height
    edit, an item height edit and a resolved-slot change each move exactly one
    answer; a foreign column never answers "newer".
  - `a_column_height_edit_is_not_a_new_item_height_edit_for_a_neighbour` — a
    weight edit moves `height` for all three members and `item_height` only for
    the edited item.
  - `a_native_height_constraint_moves_no_item_height_edit` — a native constraint
    moves the column revision and no item revision.
- `src/ecs/window_geometry.rs`:
  - `a_captured_context_is_the_strips_projected_ticket` — the captured context is
    the strip's ticket, field for field.
  - `a_captured_context_is_rejected_after_a_configuration_viewport_or_structure_change`
    — a configuration tick, a height viewport change, and a structural edit each
    invalidate the captured candidate.
- The `window_state_sync` behaviour pins pass unchanged:
  `frame_correction_yields_to_new_intent_before_commit`,
  `window_state_sync_bounds_retries_for_a_constrained_tiled_window`, and
  `unrelated_unsupported_width_does_not_block_valid_stack_frame_commit`.
- `cargo fmt`, `cargo test -p spool` (1896 passed; 0 failed; 2 ignored),
  `cargo clippy -p spool --all-targets -- -D warnings`, and `git diff --check`
  are clean.

## Considered options

- **Keep the tuple and add named constants for the indices.** Rejected: it makes
  a positional read readable, not safe; two same-typed fields can still be
  swapped.
- **Make `GeometryContext` hold the ticket and re-read the strip for the cohort.**
  Rejected: that is the second capture this ADR removes.
- **Give `intent_ticket` a mandatory eligibility predicate.** Rejected: the
  reconcile pass needs no height projection, and requiring one would stop it
  binding an intent whenever a column's height cannot be projected — a behaviour
  change dressed as a refactor.
