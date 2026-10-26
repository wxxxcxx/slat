# Logical window items: refactor record (2026-10-26)

> Refactor commit: `0116c0386e7d09e96eaffe3995e8df6234e88ff6`
> Branch: `wxxxcxx/logical-window-items` (not pushed, not merged)
> Baseline: `fc7584a`

## Goal

Hide Native Tabs from the upper layout model. A single native window and an
App-owned native tab group are the same kind of entry: one ordered **logical
window item**. The backing difference (one window vs several native tabs) lives
only in platform identity/tracking.

## Layering after the change

```text
 command entry (Action / Operation / Lua ws.*)
   │  addresses windows and columns by identity only
   ▼
 LayoutStrip ── ordered VecDeque<Column>
   │            Column = Vec<WindowItem>
   │            WindowItem { id: StackItemId, members: Vec<Entity> (private) }
   │              representative(focused) · contains(e) · members() · window_iter()
   │  width intent / height intent / ColumnId / StackItemId
   ▼
 presentation derivation (content, never type)
   │  Column::kind() = item count (single | stack; fullscreen kept on the wire)
   │  Stack  ⟷ Column Tabs: legal content overflow of the same item list
   │  one bar icon per logical item; icon/title = current representative
   ▼
 platform identity / tracking / writes
   │  is_inactive_tab(e) · tab_group_members(e) · is_tab_group()
   │  only the current representative is raised / written for item-wide effects
   ▼
 macOS (NSWindow / AX / native tab groups)
```

Rules pinned by tests:

- A one-item column and a single-window column behave identically (structure,
  representative, neighbours, `kind()`, height/width projection).
- Switching a native tab updates only the item's representative and its facts:
  item identity, item count/order, column width intent, and Column Tabs
  selection stay unchanged.
- Width/height caps and the Column Tabs bar minimum come from the current
  representative; dormant tabs contribute nothing.
- Focus/raise resolves one representative per item; no native-tabs branch.
- Both bars paint one icon per logical item.

## Old-name residual audit

`rg 'StackItem::NativeTabs|Column::NativeTabs|Column::Single|StackItem::Single|ColumnKind::NativeTabs|native_tabs_representative' src crates --type rust -g '!src/tests/**' -g '!**/tests.rs'`
→ **no matches** in non-test Rust modules.

Remaining `NativeTabs` occurrences are only:

| Location | Kind |
| --- | --- |
| `src/commands/layout_edit.rs`, `src/tests/*.rs`, `src/ecs/tabs_bar/tests.rs` | test names/comments describing native-tab fixtures |
| `docs/adr/0023`, `0024` | dated terminology notes pointing at 0026/0027 |
| `docs/adr/0026`, `0027` | decision history describing removed identifiers |
| `docs/CONTEXT.md` | `_Avoid_: NativeTabs item` vocabulary note |

No Rust type, variant, or function named `NativeTabs` remains.
`LayoutStrip::convert_to_tab_group` is the test-only regroup helper;
`representative_member` is the one backing resolver.

## Compatibility

- `ColumnKind::NativeTabs` removed. `#[serde(alias = "native_tabs")]` on `Stack`
  keeps old documents loading; new output derives `single` / `stack`
  (`fullscreen` preserved) from item count.
- `StackItemSet::NativeTabs` renamed to `StackItemSet::TabGroup` with
  `#[serde(rename = "native_tabs", alias = "tabs")]`, so the JSON key is
  unchanged: it describes an item's backing membership, never a column mode.
- Test: old `"kind": "native_tabs"` input parses to the same `WindowSet` and is
  re-emitted as `"stack"`; the item still uses the `native_tabs` key.

## Verification (all run on the refactor commit)

| Gate | Result |
| --- | --- |
| `cargo fmt --all -- --check` | clean |
| `cargo test --workspace` | 1879 + 24 + 9 + 102 + 7 passed, 0 failed, 2 ignored |
| `cargo clippy --workspace --all-targets -- -D warnings` | clean |
| `cargo check -p spool --no-default-features --tests` | clean |
| `cargo test -p spool --no-default-features` | 1719 passed, 0 failed, 2 ignored |
| `git diff --check` | clean |

New/updated coverage: `src/tests/logical_window_items.rs` (single-vs-one-member
equivalence, representative-switch invariants, dormant representative),
`src/ecs/tabs_bar/tests.rs` (one icon per logical item),
`src/ecs/render.rs` (representative-only caps; dormant tab caps ignored),
`src/tests/layout_strip.rs`, `src/tests/native_move.rs`,
`crates/shared_types/src/windowset.rs` (old wire input).

## Not verified on a real machine

- Native tab switching in a live App: only mock AX/native tests ran.
- Menu-bar Bar icon behaviour for a real tab group (one icon, icon/title follow
  the selected tab, focus/raise of the representative).
- Column Tabs bar click on a tab-group item and its frame→focus transaction.
- Space handover with a divided native group (mock tests cover the identity
  split, not AppKit ordering).
