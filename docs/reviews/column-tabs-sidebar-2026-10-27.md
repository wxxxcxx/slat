# Column Tabs sidebar: implementation report (2026-10-27)

Scope: turn the Column Tabs Bar from vertical (top/bottom, height-subtracting)
into horizontal side chrome (left/right, width-additive). Branch
`wxxxcxx/column-tabs-sidebar`, commit `942534a`, based on `main` at `6461b70`.

Design record: [ADR 0045](../adr/0045-column-tabs-bar-is-additive-side-chrome.md).

## What changed

### Configuration (`src/config/column_tabs.rs`, `src/config.rs`)

- `bar_position` is `"left"` or `"right"`; default `"right"`.
- `bar_height` became `bar_width` (default 28pt, accepted range 16–72).
- `icon_size` unchanged (6–48) and must still fit `bar_width` with 2pt of inset
  on each side.
- The table is `#[serde(default, deny_unknown_fields)]`: unknown keys are an
  error, so the removed `bar_height` key is rejected by name, and the removed
  `"top"`/`"bottom"` values fail as unknown variants. Tests cover both.

### Geometry

- `content_width` still comes from `LayoutStrip::effective_column_width` (width
  intent + constraints) and is the only width window frames read.
- `LayoutStrip` now stores the configured chrome (`bar_width`, side, default
  column mode), published by `sync_tabs_chrome` from `Config`
  (`src/ecs/layout.rs`). One mode resolution
  (`LayoutStrip::resolved_mode(index, viewport_height)`, using the retained stack
  content height) and one extent arithmetic
  (`ColumnExtent` / `column_extent(content_width, bar_width)`) feed frames,
  column positions, the strip's total width, its scroll bounds, reveal, the bar
  overlay and inspection.
- `column_extent = content_width + bar_width` for a Tabs column and
  `content_width` for a Stack column. `column_layout_anchors` advances
  `left += extent`, and a `left` bar shifts the content by `bar_width`.
- Window frames and reveal targets use the content rectangle only; the strip's
  range and total width use the extent. `ColumnSlot` in `src/position.rs` now
  carries `layout_x`, `width` (content) and `extent`.
- `place_tabs_bar(content, bar_width, side)` changed from a vertical function
  taking a viewport and item minimums to a horizontal one returning the content
  rectangle unchanged plus the bar beside it. `TabsBarSuppressed` lost the
  native-minimum variant and now has `NoBarWidth`, `NoContentWidth`,
  `Unrepresentable`.
- Deleted the dead height-suppression path: `RenderWindow::vertical_min`,
  `PlannedTabsItem::vertical_min`, `padded_vertical_min`, and the render-side
  minimum list.

### Bar internals (`src/ecs/tabs_bar/`)

- `layout.rs` now owns `BarStack`: one square cell per item (cell edge = bar
  width), stack height, clamped scroll, visible cells, and the y→index hit test.
  Drawing, tooltip rectangles and clicks all read it.
- The bar manager keeps each bar's icon scroll (keyed by Space and column), folds
  surface scrolls into it in `begin_frame`, clamps it with
  `stack_scroll_limit` before publishing a plan, and drops it when a bar stops
  being published. A scroll on the bar never becomes a `TabsScroll`/`TabsSelect`
  action.
- `TabsBarScroll` now names `space` and `column`; `TabsBarPlan` carries `scroll`.
- The bar rectangle is derived from the published content frame of the active
  item (`windows.target_frame`), so it hugs the content the user sees and cannot
  overlap it or a neighbouring column.

### Diagnostics and docs

- `space layout inspect` (`src/inspection/spool.rs`) now reports `bar_width` and
  `column_extent` per column next to `current_width`.
- Updated: `config/default.lua`, `docs/CONFIGURATION.md` §7,
  `docs/WINDOW_POLICY.md` (Tab Bar geometry and icon band),
  `docs/CONTEXT.md` (Column Tabs Bar, new Column Extent entry),
  `docs/ARCHITECTURE.md` (module map rows for `src/column_tabs.rs` and
  `src/ecs/tabs_bar/`, plus a Column Tabs bar presentation section),
  `docs/adr/README.md`, and ADR 0026 (bar geometry marked superseded by 0045).

## Tests

New and updated coverage:

- `src/config/column_tabs.rs`: defaults (right/28/16), both side spellings,
  rejected `"top"`/`"bottom"` spellings, `bar_width` and `icon_size` ranges,
  icon-fits-bar rule.
- `src/config.rs`: default table, `left`/`right` round trip, removed
  `bar_height` key rejected by name, icon-fits-bar rejection, unknown field
  rejection.
- `src/column_tabs.rs`: right/left bars beside unchanged content, disjoint
  rectangles summing to the extent, both sides differing by one extent,
  no-width/no-content suppression, narrow content with a wide bar,
  `column_extent` overflow.
- `src/ecs/tabs_bar/layout.rs`: square cells, stack height, clamped scroll,
  visible-only cells, y→index hit test at edges, after a scroll, with more icons
  than fit, and degenerate bars.
- `src/ecs/tabs_bar/tests.rs`: a scroll moves the band and dispatches no action,
  clamping and re-clamping, and a returning bar starting at the top.
- `src/tests/column_tabs_sidebar.rs` (system tests on the mock platform): Tabs
  column reserves the bar and pushes later columns right, Stack reserves nothing,
  Stack→Tabs→Stack leaves the window frame untouched, auto overflow alone
  reserves the bar, `left` shifts the content without narrowing it, a wider bar
  only widens the reserved space, a narrow column with a 72pt bar is legal and
  scrolls, reveal targets the content width while the range measures the extent,
  extents accumulate across columns, and a one-item Tabs column reserves the bar.
- Updated render/layout/presentation specs to the new geometry (a Tabs item fills
  the whole viewport; the bar sits beside the content), including the
  config-reload reprojection test, which now asserts the column extent and the
  unchanged window frame in the same frame the reload appears in.

Results (all run in this worktree):

| Command | Result |
| --- | --- |
| `cargo fmt --check` | clean |
| `cargo test -p spool` | 2089 passed, 0 failed, 2 ignored |
| `cargo test --workspace` | 2089 / 24 / 9 / 103 / 7 passed, 0 failed |
| `cargo clippy --workspace --all-targets -- -D warnings` | clean |
| `git diff --check` | clean |

## Residual risks and open items

- **Not verified on a real machine.** Icon drawing at 28pt, scroll feel,
  click-after-scroll hit accuracy, multi-display placement and Mission Control
  hiding are covered only by pure-layout tests and mock-platform system tests.
- **Predicate divergence in rare participation states.** The extent decision uses
  the strip's retained stack content height, while the Tabs command gate
  (`tabs_participants`) and Render's per-item eligibility use participation
  predicates. When those disagree for a column (a member that is not a Tabs
  participant), the column can reserve bar width without a bar being drawn: a
  gap, never an overlap, because the bar rectangle comes from the published
  content frame.
- **First frame after a Space becomes visible.** The bar rectangle needs a
  published content frame; until Render publishes one there is no bar.
- **Scroll direction on hardware.** The bar treats a positive `AppKit`
  `scrollingDeltaY` as "band moves down" (offset decreases), matching a flipped
  view; the feel is untested on hardware.
- **Unused accessor cleanup.** `ColumnExtent::content_width`/`side` were removed
  because nothing outside tests read them; if a future caller needs them they
  should be added back with a real consumer.
