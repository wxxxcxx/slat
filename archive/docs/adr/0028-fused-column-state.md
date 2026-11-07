# 0028. One structural owner: the column holds its intent, the item holds its height state

- Status: Accepted
- Date: 2026-10-27
- Amends the item/column model of [0027](0027-logical-window-items.md) without
  changing what a logical item or a column *means*.

## Context

ADR 0027 collapsed the column/item *type* variants, but the layout kept two
parallel representations of the same facts underneath:

- `LayoutStrip` stored `columns: VecDeque<Column>` **and**
  `column_states: VecDeque<ColumnState>`, aligned only by position. Every
  structural edit had to edit both deques in the same order. Insert, move,
  append, remove, swap, stack, unstack, tab-group regroup, out-of-window
  extraction, and the test fixture each carried that pair of edits — twelve
  sites, three of which asserted the pairing with `expect("column metadata")` or
  `unwrap()`. A new structural operation had to remember to update both
  collections; forgetting one produced a silent column/intent mismatch.
- `WindowItem { id, members }` and `StackItemState { id, members, weight,
  intent_revision, native_height_constraint }` were two records of the same
  logical item: membership and identity in one, membership and height intent in
  the other.
- `sync_height_items()` therefore existed to re-derive the second record after
  every structural edit. It matched by `id` first, then by **any shared member**,
  then allocated a new id, then de-duplicated with a `used` set. Which item
  inherited which authored weight was therefore decided by a heuristic whenever
  ids did not line up — for example when one item was split across two strips,
  or when a structural edit rebuilt an item from the same backing window.

The result was exactly the class of coupling ADR 0027 removed one level up: an
author could only be correct by editing two things that had to agree.

## Decision

### 1. `Column` owns its intent state

`Column { state: ColumnState, items: Vec<WindowItem> }`. `ColumnState` keeps the
identity (`ColumnId`), width intent and `intent_revision`, height policy and
`height_revision`, scroll offset, and the configuration/native width
constraints. It no longer contains any item list.

`LayoutStrip` stores one `VecDeque<Column>` and nothing parallel to it.
`column_state(index)` and `column_states()` remain the read surface; they are
borrow views of the column at that position. Moving, splitting, merging, or
replacing a column moves or replaces its intent in the same value, so there is
no pairing to maintain and no index to `expect`.

### 2. `WindowItem` owns its height state

`WindowItem { id, members, weight, height_intent_revision,
native_height_constraint }`. `StackItemState` is deleted.

`weight` is the authored share of the column's content height,
`height_intent_revision` advances only on a real weight edit (ADR 0011), and
`native_height_constraint` stays an observation attached to the item it was read
for. Membership and height intent are now the same value, so they cannot
disagree, and an item cannot lose its height state by being moved.

### 3. Structural edits move item values; nothing re-associates them

`sync_height_items()` is deleted. `structure_changed()` is only the
`structure_revision` bump. Concretely:

- **stack** appends the source column's items to the target column's item list;
- **unstack** splits one item out into a column with a fresh `ColumnId`;
- **regroup / native tab reorder** rewrites an existing item's membership
  (`WindowItem::rebind`) and keeps its identity, weight, and revision;
- **out-of-window extraction** clones the strip, drops members from both sides,
  and gives each surviving half of a divided item its own fresh identity while
  the authored weight stays on the half;
- **remove** drops the member, and a column with no item left takes its identity
  with it.

Item identity is inherited by carrying the item value across the edit, not by
matching a previous snapshot. A caller that builds a *new* item for a window that
already has one gets a new logical item with the default weight
(`WindowItem::single` / `WindowItem::group`); member overlap is no longer an
identity signal. That is a deliberate behaviour change, and it is the only
observable difference: the heuristic branches are gone rather than emulated.

### 4. Identity and revision invariants are unchanged

`ColumnId` still survives reordering, split (on the remainder), and stack (on the
target); `TabsSelectionState`, `TabsOwned.column`, and `TabsBarClick.column`
depend on it. `structure_revision` still advances exactly once per structural
edit. `intent_revision` (width) still advances only on an authored width edit,
and `height_revision` only on an authored height edit.

## Consequences

- The twelve paired-edit sites collapse to one edit each; `expect("column
  metadata")` and the `unwrap()`s that asserted the pairing are gone.
- `sync_height_items`, `StackItemState`, `LayoutStrip::column_states` (as a
  container), `ColumnState::height_items`, and
  `LayoutStrip::append_column_with_state` no longer exist. A column's intent
  cannot be passed separately from the column, because it is inside it.
- Readers that used to compare the two lists as a consistency check — for
  example the render planner's `height_items.len() != items.len()` gate, or the
  Column Tabs icon builder zipping a state slice with an item slice — now read
  one list and cannot see a mismatch.
- Height state is no longer "repaired" after an edit, so a structural edit that
  rebuilds an item from scratch intentionally resets its authored weight. Code
  that wants a weight to survive must move the item, not replace it.
- Wire and script compatibility is untouched: the inspection JSON keeps the same
  keys (`height_items`, `id`, `weight`, `intent_revision`,
  `native_height_constraint`, `windows`), `WindowSet` and operation history are
  unchanged, and no `ColumnId` or `StackItemId` changes meaning.
- Cost: `WindowItem` is larger by one `f64`, two `u64`-sized fields, and an
  `Option<HeightConstraint>`; item lists are still `Vec`-backed and clone on the
  same paths as before.
