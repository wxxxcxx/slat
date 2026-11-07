# 0026. Column Tabs are not Native Tabs, and the name Deck is retired

- Status: Accepted; identifier names superseded by
  [0027](0027-logical-window-items.md); bar geometry superseded by
  [0045](0045-column-tabs-bar-is-additive-side-chrome.md) and then by
  [0049](0049-column-tabs-bar-floats-outside-column-layout.md)
- Date: 2026-10-26
- Supersedes the naming, not the behaviour, of
  [0023](0023-axis-fit-and-stack-deck-presentation.md) and
  [0024](0024-tiling-eligibility-floating-and-deck-commands.md)

## Context

Two different things were both spelled either `Tabs` or `Deck`, and each name
meant the wrong thing for at least one of them.

**Native Tabs** are macOS/App-owned tab groups: several native windows that the
application itself presents as tabs, of which the application shows its own
selected member. Spool does not draw them, cannot reorder them, and must not
present them as separate columns entries. They arrived as
`Column::Tabs(Vec<Entity>)` and `StackItem::Tabs(Vec<Entity>)`, so `Tabs` in code
meant "a native group" while `Tabs` in conversation meant something else
entirely.

**Deck** was the product name for a column presentation added in ADR 0023/0024:
when a column's legal stack content is taller than the viewport, every stack item
is given the viewport area, they overlap, and exactly one is the active/front
item. That is not a native tab group and has nothing to do with macOS tabs — yet
it competes for the word "tabs" in every sentence, and users had no name for the
thing they were actually looking at.

On top of the naming problem, the presentation had no direct manipulation. The
only ways to move between a column's items were a keybinding (`TabsNext` /
`TabsPrevious`), a bound scroll, or focusing a window by other means. There was
no visible affordance for "which items does this column hold", and no way to pick
one with the pointer.

## Decision

### 1. Two names, two concepts

- **Native Tabs** is the code and documentation name for an App-owned tab group.
  The variants were renamed so nothing spells them merely `Tabs`:
  `Column::NativeTabs`, `StackItem::NativeTabs`, `StackItemIter::NativeTabs`,
  `ColumnWindowIter::NativeTabs`, `ColumnKind::NativeTabs`, and
  `StackItemSet::NativeTabs` on the script-facing window set. The one resolver
  for a group's representative was `native_tabs_representative`, and
  `LayoutStrip::convert_to_tabs` was `convert_to_native_tabs`. The script-facing
  `ColumnKind`/`StackItemSet` keep a deserialize alias for the old `tabs`
  spelling so existing scripts keep loading.
  **Superseded by [ADR 0027](0027-logical-window-items.md):** the layout variants
  `Column::NativeTabs`, `StackItem::NativeTabs`, and `ColumnKind::NativeTabs` no
  longer exist. A native group is one `WindowItem` backed by several windows; the
  wire item type is `StackItemSet::TabGroup` (same JSON key `native_tabs`), and a
  tab-group column reports the item-count derived `single`/`stack` kind. The
  distinction between the two concepts is unchanged.
- **Column Tabs** replaces Deck as the product and code name: `ColumnPresentationMode::TabsFill`,
  `TabsPresentationState`, `TabsSelectionState`, `TabsOwned`, `TabsRaiseState`,
  `TabsStep`, `TabsScroll`, `TabsSelect`, `TabsRuntimeMode`, the
  `column_tabs` configuration table, and the module `src/column_tabs.rs`. New
  code, help text, diagnostics, and documentation use only these names. The
  deprecated spellings `options.deck_runtime`, `Action::DeckStep`,
  `Action::DeckScroll`, and the `spool deck …` CLI prefix keep loading so an
  existing setup is not broken by the rename; setting both runtime spellings to
  different modes is an error rather than a silent override.

### 2. Column Tabs presentation is a whole-window presentation

A Column Tabs column presents exactly one stack item at a time filling the
column's window viewport; the other items keep the same area and stay presented
but are not frontmost. Mode selection is unchanged from ADR 0023/0024: content at
most the whole Display viewport stays `Stack`; only legal overflow selects
`TabsFill`; tiling eligibility stays a whole-Display-viewport decision, so this
decision does not widen, shrink, or re-float anything.

### 3. A clickable bar, outside the window viewport

**Superseded by [0045](0045-column-tabs-bar-is-additive-side-chrome.md):** the bar
is now vertical side chrome whose width is added beside the window content, not a
full-width bar whose height is subtracted from the window viewport. The click
contract in §4 is unchanged.

Every shown Column Tabs column gets a Spool-owned bar of application icons:

- The bar is a non-activating, borderless panel owned by Spool, exactly as wide
  as the column, one icon per stack item in stack order, equal shares of the
  column width, one icon per item (a Native Tabs group contributes its selected
  representative only).
- The bar's height is **subtracted** from the column's window viewport, at the
  bottom by default or the top when configured. Windows are never drawn under
  the bar.
- Configurable: `column_tabs.bar_position` (`"bottom"` default, `"top"`),
  `column_tabs.bar_height` (default 28pt), `column_tabs.icon_size` (default
  16pt, must fit the bar).
- Only Column Tabs columns show a bar. `Single` and non-overflowing stack
  columns show none.
- If an item's padded native minimum is taller than the viewport left after the
  bar, the column keeps the previous safe full-height presentation and the bar is
  hidden for that column, with the reason recorded. This is a presentation
  fallback, not an eligibility change: it never becomes `TooLarge`, never floats
  an item, and never rewrites authored intent.

### 4. A click is an identity, not a coordinate

Clicking an icon selects that item and then focuses and raises its
representative window through the existing frame→focus transaction and its
permit/stale-generation rules. The click crosses the platform boundary as
`Action::TabsSelect { space_id, column_id, item_id, generation }` — never as a
screen coordinate — and admission re-resolves the target against current state:
the Space must be its own display's active visible Space, the column must still
be that Column Tabs column at the stated structure generation, and the item must
still be an eligible participant. Anything else is a no-op.

Overlay lifecycle follows the Space that justifies it: the bar exists only on the
display and Space that are actually showing it, and is removed for Mission
Control/Exposé, an invisible Space, a column that stopped being Column Tabs, or a
column with no presented windows.

## Consequences

- Every `Deck` identifier in code, help output, diagnostics, and current
  documentation is gone; the name survives only in dated records (research,
  reviews, the two renamed ADRs' titles) with a terminology note pointing here.
- Two words stop colliding: "Native Tabs" is what the App owns, "Column Tabs" is
  what Spool presents, and the Column Tabs bar is the only pointer affordance.
- The configuration surface grows by one table (`column_tabs`) plus a renamed
  runtime mode with a checked deprecated alias.
- One icon per stack item is now one icon per logical window item, so a native
  tab group paints exactly one icon whose title and id follow its selected tab
  ([ADR 0027](0027-logical-window-items.md)).
- The bar is one more Spool-owned overlay to keep in step with Spaces, displays,
  Mission Control, and configuration reloads. The geometry is one shared pure
  function (`place_tabs_bar`) so the frames and the bar rectangle cannot disagree.
- Real-machine verification of the bar (icon rendering, non-activation, click
  routing, multi-display placement, Mission Control hiding) is not part of this
  decision's implementation commit and remains open.
