# 0043. Structural membership has one command surface

- Status: Accepted
- Date: 2026-10-29
- Implements A14 of
  [rule-redundancy-audit-2026-10-27](../reviews/rule-redundancy-audit-2026-10-27.md).
  It completes the "structural membership" half that
  [0041](0041-placement-is-one-fact-and-one-writer.md) and
  [0042](0042-one-landing-for-a-layout-decision.md) explicitly left open, and it
  keeps every rule those two established: the placement fact still has one writer,
  the layout decision still has one landing, and a demotion still reaches the strip
  through the placement writer rather than editing it. It keeps
  [0025](0025-visible-sliver-parking.md) (parking keeps a column),
  [0027](0027-logical-window-items.md) and
  [0028](0028-fused-column-state.md) (a column and its items travel together),
  [0031](0031-tiling-is-the-sticky-policy-owner.md) (the `Tiling` record owns the
  sticky reason), and [0033](0033-focused-column-insertion.md) (a new window opens
  a column after the anchored column). It changes no reveal, focus, Tabs, height,
  config, or Space-topology rule.

## Context

`docs/ARCHITECTURE.md` claimed that structural membership "keeps its existing
owners" and that a third writer must not be added. The claim could not be checked
and was not true: audit A14 counted nineteen production sites that added a window
to a `LayoutStrip` or removed one, spread over `triggers.rs`, `workspace.rs`,
`systems.rs` and `native_space.rs`. ADR 0041 then moved the placement consequence
into `placement.rs`, which is one more site, and A12/A13 added the retile
transaction's two edits. Every site decided on its own what the edit meant:

| Meaning | Sites before this ADR |
| --- | --- |
| a new window arrives after an anchor | `triggers.rs` arrival → `enter_layout` |
| a retile re-enters | `triggers.rs` retile → remove + `enter_layout` |
| a window leaves because it floats or was demoted | `placement.rs`, `triggers.rs` floating observer |
| a window is minimized or hidden | `triggers.rs` visibility trigger |
| native fullscreen takes it, or gives it back | `workspace.rs` (two sites) |
| native Space membership changed | `triggers.rs` Space change, `workspace.rs` reassignment, `native_space.rs` (three sites) |
| the entity is going away | `triggers.rs` despawn |
| a whole layout is carried across a Space boundary | `native_space.rs` (six sites), `workspace.rs` (three), `commands/transfer.rs` (two) |
| the native window list is the authority | `systems.rs` (two sites) |

Two facts made a single "writer count" impossible to state. First, the edits have
genuinely different lifetimes: a new window arrives, a hidden window leaves with a
remembered slot, a Space handover carries a whole layout, and a despawn has nothing
to remember. Collapsing them into one boolean writer would have to drop the
remembered slot (`PreviousTiledStrip`) or the carried column identity. Second, the
whole-strip operations are not single-window edits at all: `append_strip` and
`take_windows_preserving_layout` move columns with their identity, order, height
policy and item weights (ADR 0028), which a loop of `remove` + `append` cannot
reproduce.

## Decision

### 1. One named edit for one window, with a reason

`src/ecs/membership.rs` owns the surface:

| `MembershipEdit` | Meaning |
| --- | --- |
| `Enter { entity, placement }` | join as a fresh column at an explicit anchor; an anchor that no longer resolves appends |
| `Restore { entity, index }` | re-join at the column slot the window left |
| `Leave { entity, reason }` | stop being a member |

`reason` is a `Departure`: `Placement`, `Hidden`, `Fullscreen`, `SpaceChange`,
`Retire`, `Retile`, `Handover`. It records the decision that owns the change and
never changes what the edit does. `apply` returns a `MembershipChange` with the
column an entering edit landed in and the index a leaving edit vacated, so a caller
queues `PreviousTiledStrip` from the same answer it just applied instead of
re-reading the strip.

`apply` is idempotent for every variant. That is not a coincidence to preserve: the
systems that call it run more than once per frame, so "entering a member" and
"leaving a non-member" must be no-ops.

### 2. A whole-layout move is a named batch command, not a loop of edits

| `membership::batch` | Meaning | Why it cannot be single-window edits |
| --- | --- | --- |
| `handover(target, carried)` | a carried layout lands in the target | it carries column identity, order and item weights |
| `extract(source, selected)` | split a group out of a strip | stacks and native tab groups are split by item, not by window |
| `rebuild(strip, present)` | reconcile the strip to the native window list | the native list is the authority for the whole strip at that moment |
| `admit_group(strip, group)` | one logical item lands as one column | a native tab group is one item with several backing windows |
| `adopt_column(strip, column)` | one carried column joins a strip being built | the column value carries its own intent |

Each batch command is one command in the audit trail, and its name says which
authority decided. A Space handover is one `handover`, not an unbounded number of
membership writes.

### 3. The strip primitives stop being a public entry point

`LayoutStrip`'s structural methods (`append`, `insert_at`, `insert_after`,
`remove`, `append_column`, `append_strip`, `append_tab_group`,
`insert_tab_group_at`, `take_windows_preserving_layout`) remain the implementation
layer, and `src/tests/membership.rs` scans the production tree for calls to them on
a strip binding. The scan allows exactly two files — `ecs/layout.rs`, which holds
the primitives and the one anchor decision (`enter_layout`), and
`ecs/membership.rs`, which holds the commands.

Two things are deliberately outside the surface:

- **Column and item ordering.** `move_column_relative` and `swap_items` reorder
  members that are already in the strip. They add and remove nothing, so they are
  not membership edits.
- **A transactional proposal.** `commands/layout_edit.rs` edits a *clone* of a
  strip and commits it only when the whole proposal is valid. That is a proposal
  boundary, and the clone is never a live strip.

### 4. Parking is not a membership edit

`ParkedTile` changes a tile's target; the tile keeps its column (ADR 0025). The
surface therefore has no `Park` variant, unlike the grouping audit A14 originally
suggested. `WindowVisibility` and `NativeFullscreen` state the platform's
permission, and the strip departure that follows each of them is a named `Leave`.

## Consequences

- "Who changed this strip's structure?" is answered by the call site: the edit, the
  reason, and the batch command. A new writer is a new visible line, and the scan
  fails if it is a raw strip mutator.
- `docs/ARCHITECTURE.md` no longer states an owner count it cannot check. It lists
  the writer set, the batch commands, and the two exceptions.
- The demotion, retile, minimize, fullscreen, Space-move and despawn paths keep
  their existing order and lifetime. Nothing was merged across lifetimes: a hidden
  window still remembers its slot, a retile still leaves every strip before
  re-entering, and a handover still carries the whole layout.
- `layout::enter_layout` keeps its name and its anchor rule (ADR 0033); it now
  delegates the structural edit instead of performing it.
- The count of *writers* went down, but the count of *edit sites* did not: the audit's
  nineteen sites are still nineteen places that decide something about membership.
  The difference is that each one now names its reason and cannot touch the
  structure directly.
- Not done here, and not claimed: `Floating` is still not a derived query surface,
  and the placement writer still drops the departure half. The remaining C3 work is
  the read side, not this command surface.

## Verification

- `src/tests/membership.rs` (12 tests): `Enter` lands after the whole anchored
  column and never joins it; an unresolved anchor appends; `Restore` returns to the
  remembered slot; `Leave` keeps the survivors' column identity and advances the
  structure revision once; enter, restore and leave are idempotent; leaving one
  member of a native tab group keeps the item and the other member; `handover`
  carries column order, column identity and authored item weights without
  duplicating a member the target already held; `extract` splits a tab group
  without reusing either column identity; `rebuild` keeps the surviving order and
  reports what it changed; `admit_group` lands one item and regroups at the lowest
  index; every `Departure` and edit variant is constructed in production; parking
  and the participation projection write no membership; and the source scan for raw
  strip mutators passes.
- The whole suite (`cargo test -p spool`, 2058 tests) covers the behaviour this ADR
  claims to preserve: new-window and retile anchors (`window_insertion.rs`,
  `layout_strip.rs`), restore and minimize (`tiled_visibility.rs`,
  `hidden_space_layout.rs`), Space handover and reassignment (`native_move.rs`,
  `native_space_projection.rs`, `space_handover_intake.rs`), parking
  (`tiled_visibility.rs`), floating and demotion (`floating_windows.rs`,
  `placement.rs`, `tiling.rs`), and participation (`participation.rs`).
