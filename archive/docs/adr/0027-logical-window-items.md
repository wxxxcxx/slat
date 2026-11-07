# 0027. Logical window items: Native Tabs are a backing detail, not a layout mode

- Status: Accepted
- Date: 2026-10-26
- Narrows the identifiers of [0026](0026-column-tabs-vs-native-tabs.md) without
  changing what Column Tabs or Native Tabs mean

## Context

ADR 0026 separated the two names, but the layout model still carried Native Tabs
as a structural variant:

- `Column::Single(Entity)`, `Column::Stack(Vec<StackItem>)`, and
  `Column::NativeTabs(Vec<Entity>)` were three column variants, and
  `StackItem::Single` / `StackItem::NativeTabs` two item variants.
- Every upper layer matched those variants: layout edits, navigation, focus and
  raise order, the render planner, the Column Tabs runtime and bar, the menu-bar
  Bar projection, inspection output, and the script-facing `WindowSet`. Each
  `match` was a place where a native tab group could accidentally be treated as a
  different kind of thing instead of as one entry that happens to be backed by
  several native windows.
- The variants also let the model say things it should not: a one-item "stack"
  column versus a single window, and a "native tabs column" that is really a
  column holding one item. Presentation followed the variant instead of the
  content.

The product rule is simpler: at the layout level there is exactly one ordered
list of **logical window items** per strip. An item may be backed by one native
window or by an App-owned native tab group. Which of the two it is matters to
platform identity/tracking only.

## Decision

### 1. One item type, one column shape

`WindowItem` is the only upper-layer item type. It owns:

- a stable identity (`StackItemId`), which survives representative changes,
  reordering, stacking, and height edits;
- a private backing list of native windows, first member = remembered selection.

Its public surface is limited to the questions upper layers may ask:
`representative(focused)`, `contains(entity)`, `members()` (platform tracking
only), `id()`, and `window_iter()`.

`Column` is one ordered `Vec<WindowItem>`; a single window is a one-item column.
`StackItem`, `StackItemIter`, and `ColumnWindowIter` are gone, so no upper layer
can match a native tab group. `WindowItem::is_tab_group()` and
`LayoutStrip::is_inactive_tab()` are the only backing-aware reads, and they stay
inside the layout/platform boundary.

### 2. Presentation follows content, not type

`Column::kind()` derives `ColumnKind` from the item count (one item = `Single`,
several = `Stack`, native fullscreen preserved). No layout, render, focus, bar,
inspection, or command path branches on "native tabs". A one-item column is a
Stack of one item in the projection; Column Tabs presentation is derived from
overflow, exactly as before.

### 3. Switching a native tab changes facts only

When the App selects another tab in a native group, Spool moves the item's
remembered representative and re-reads that surface's facts. The item's identity,
its position, the column's width intent, and the Column Tabs selection do not
change. Bars paint one icon per logical item; that icon's title and id follow the
current representative.

### 4. Constraints belong to the visible surface

Width and height caps, and the native minimum height used to place a Column Tabs
bar, are read from the item's current representative only. Dormant tabs never
contribute a merged minimum/maximum to the item.

### 5. Compatibility is serialization-only

The script-facing `WindowSet` keeps its existing wire spellings:

- `ColumnKind::NativeTabs` is removed. It deserializes as `Stack`
  (`#[serde(alias = "native_tabs")]`) and is never emitted again; new output
  derives `single`/`stack`/`fullscreen` from the item count.
- `StackItemSet::NativeTabs` becomes `StackItemSet::TabGroup` in Rust, with
  `#[serde(rename = "native_tabs", alias = "tabs")]`, so old and new documents
  keep the same JSON key: it describes an item's backing membership, not a column
  mode.
- The test-only regroup helper is `LayoutStrip::convert_to_tab_group`; it rebinds
  one item and never introduces a column variant.

## Consequences

- Upper layers stop being able to distinguish a native tab group from a single
  window, which is the invariant the product wants. The audit is mechanical:
  `StackItem::NativeTabs`, `Column::NativeTabs`, and `Column::Single` no longer
  appear outside platform tracking, compatibility parsers, tests, and history.
- A native group now contributes one bar icon in the menu-bar Bar as well as in
  the Column Tabs bar; previously the Bar painted every tab.
- Item identity re-association is explicit (`StackItemId` on `WindowItem`) rather
  than inferred from member overlap, so a representative change cannot split or
  replace an item's height state.
- The width/height projection is item-level: switching a tab may change the
  item's projected size because the visible surface changed. That is intended.
- Real-machine verification of native tab switching, bar icons, and focus/raise
  ordering is still outstanding; the change is covered by unit tests and mock
  platform tests only.
