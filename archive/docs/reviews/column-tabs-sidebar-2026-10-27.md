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
  `left += extent`, writes `slot_left`, and a `left` bar shifts only
  `content_left` by `bar_width`.
- Window frames use the content rectangle. Focus reveal, column positions, the
  strip's range and total width use the complete extent. `ColumnPlacement` keeps
  `slot_left` separate from `content_left`, and `ColumnSlot` now carries only the
  complete slot (`layout_x`, `width`) so reveal and scroll cannot split.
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
- The bar rectangle is the **column's**: `bar_content_slot` takes the column's
  content edge and the whole viewport height from the strip's own column placement
  (`LayoutStrip::column_positions_with_observed`, the projection that positions the
  windows) plus the strip's resting offset, then goes through `place_tabs_bar`. The
  published frame of the window in front (`windows.target_frame`) is readiness
  evidence only. (This replaced an earlier version that hugged that frame; see
  "Review fixes" below.)

### Diagnostics and docs

- `space layout inspect` (`src/inspection/spool.rs`) now reports `bar_width` and
  `column_extent` per column next to `current_width`.
- Updated: `config/default.lua`, `docs/CONFIGURATION.md` §7,
  `docs/WINDOW_POLICY.md` (Tab Bar geometry and icon band),
  `docs/CONTEXT.md` (Column Tabs Bar, new Column Extent entry),
  `docs/ARCHITECTURE.md` (module map rows for `src/column_tabs.rs` and
  `src/ecs/tabs_bar/`, plus a Column Tabs bar presentation section),
  `docs/adr/README.md`, and ADR 0026 (bar geometry marked superseded by 0045).


## Review fixes (2026-10-27)

Two review findings, both about an invariant that two readers could answer
differently. Both are fixed in a third commit on this branch.

### 1. The mode decision has exactly one production entry point

`LayoutStrip::resolved_mode(index, Some(viewport_height))` is now the only place
production code asks which mode a column presents in. It keeps
`resolve_column_mode` (the pure boundary rule) as its own implementation detail, so
`resolve_column_mode` has exactly one production caller. Removed:

- `ecs/column_tabs_presentation.rs::tabs_participants` lost its
  `default_mode: ColumnDefaultMode` parameter and no longer recomputes the mode
  from this frame's `effective_stack_heights_for` content height. It still checks
  the height projection (a blocked projection refuses with
  `ProjectionUnavailable`) and still refuses pinned Stack columns with
  `PresentsAsStack`, but the mode answer comes from the strip.
- `commands/column_mode.rs`'s `Cycle` arm reads the current mode from
  `strip.resolved_mode`, not from `placement.height_eligible` plus a second
  `resolve_column_mode` call. It still refuses a blocked projection with
  `ColumnUnavailable`, so a blocked projection is never treated as Stack and
  flipped to Tabs.

Effect: the column extent (which reserves the bar width), Render's planned Tabs
columns, the Tabs permit, and `column-mode cycle` read one mode. A column that
reserved the bar width is exactly the column the permit permits. A guard test
(`only_the_strip_resolves_a_column_mode`) fails if any of those modules calls
`resolve_column_mode(` again.

### 2. The bar rectangle comes from the column, not from the window in front

`ecs/tabs_bar/mod.rs::update_tabs_bars` no longer uses the active item's
`target_frame()` as the bar's `content_slot`. It collects one column placement for
the strip (`LayoutStrip::column_positions_with_observed`, with the strip's viewport
height) and derives the slot through the new `bar_content_slot`:

```text
content_slot.x      = strip_origin.x + placement.content_left
content_slot.width  = placement.content_width
content_slot.y      = viewport.min.y
content_slot.height = viewport.height()
```

`windows.target_frame(content_window)` remains, but only as readiness evidence: a
column Render has not published gets no bar. The strip origin is the strip's
presented `Position` — the same value `render_desktop_layout` adds to
`content_left` — so a bar tracks a scrolling strip exactly as its windows do.

Effect: a window narrowed by a native maximum (centred inside its column) can no
longer pull the bar into the middle of the column, and a window shortened by one
can no longer shorten the bar below the viewport height. Left and right bars both
sit on the column's whole content edge at the whole viewport height.

### New and changed tests

- `ecs/tabs_bar/tests.rs`: a recording `TabsBarSurface` plus a one-column world
  fixture that runs the live `update_tabs_bars`. `a_narrower_published_window_never_pulls_the_bar_off_the_content_edge`,
  `a_shorter_published_window_never_shortens_the_bar`, and
  `a_left_bar_sits_on_the_content_edge_at_the_full_viewport_height` publish a
  frame that is narrower and shorter than its column and assert the bar keeps the
  column's content edge, the configured width, and the whole viewport height. All
  three fail against the previous frame-following geometry (checked by temporarily
  restoring it: bar x 350 instead of 400, y 194 instead of 20, height 400 instead
  of 748).
- `ecs/column_tabs_presentation.rs::tests::the_tabs_permit_agrees_with_the_bar_width_the_column_reserved`:
  the permit and `column_bar_width` are asked on the same column in three states
  (auto overflow, pinned Stack, pinned Tabs on fitting content) and must agree.
- `tests/column_mode.rs::cycle_pins_the_mode_the_column_actually_presents`:
  `cycle` flips the reserved bar width in the same change that flips the pin.
- `tests/column_mode.rs::only_the_strip_resolves_a_column_mode`: the source-level
  guard described above.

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
  clamping and re-clamping, a returning bar starting at the top, and — from the
  review fix — the live planner's bar rectangle against a narrower, shorter, and
  left-side published window.
- `src/tests/column_tabs_sidebar.rs` (system tests on the mock platform): Tabs
  column reserves the bar and pushes later columns right, Stack reserves nothing,
  Stack→Tabs→Stack leaves the window frame untouched, auto overflow alone
  reserves the bar, `left` shifts the content without narrowing it, a wider bar
  only widens the reserved space, a narrow column with a 72pt bar is legal and
  scrolls, right/left bar focus reveals show content and bar together, Stack keeps
  content-only geometry, an oversized extent keeps both edges reachable, extents
  accumulate across columns, and a one-item Tabs column reserves the bar.
- Updated render/layout/presentation specs to the new geometry (a Tabs item fills
  the whole viewport; the bar sits beside the content), including the
  config-reload reprojection test, which now asserts the column extent and the
  unchanged window frame in the same frame the reload appears in.

Results from the implementation review (before the follow-up reveal fix):

| Command | Result |
| --- | --- |
| `cargo fmt` | applied, `cargo fmt --check` clean |
| `cargo test -p spool` | 2095 passed, 0 failed, 2 ignored |
| `cargo test --workspace` | 2095 / 24 / 9 / 103 / 7 passed, 0 failed |
| `cargo clippy --workspace --all-targets -- -D warnings` | clean |
| `git diff --check` | clean |

The counts are from the review-fix commit; the pre-fix commit reported 2089 for
`spool`, and the six tests added by the review fix account for the difference
(three bar-geometry tests, one Tabs-permit test, `cycle` agreement, and the
single-mode-owner guard).

Follow-up `0047`: focus reveal now targets the complete column extent. This adds
three mock-platform reveal tests (right bar, left bar, Stack), one pure
position-mode test, and one placement test separating `slot_left` from a left
bar's `content_left`. The integration follow-up also covers manual horizontal
scrolling moving the bar off screen before the next reveal restores it, and
`Center` keeping its content-edge anchor while the complete slot range clamps the
write. The original result table is retained as the historical implementation-run
record rather than rewritten into a newer count.

Follow-up validation on 2026-10-28 after merging horizontal overflow: the full
verification record is the one below; real macOS behavior was not exercised.

## Residual risks and open items

- **Not verified on a real machine.** Icon drawing at 28pt, scroll feel,
  click-after-scroll hit accuracy, multi-display placement and Mission Control
  hiding are covered only by pure-layout tests and mock-platform system tests.
- **Member eligibility, not mode.** The mode question now has one answer: the
  column extent that reserves the bar width, Render's planned Tabs columns, the
  Tabs permit, and `column-mode cycle` all read `LayoutStrip::resolved_mode`, so
  they cannot disagree about whether a column is a Tabs column. One narrower gap
  remains: the extent reserves the bar width from the strip's retained stack
  content, while the permit and Render's per-item eligibility additionally require
  every member to be a Tabs participant. A column holding a member that is not one
  can therefore reserve bar width without a bar being drawn — a gap, never an
  overlap, because the bar rectangle is measured from the column's content edge.
- **First frame after a Space becomes visible.** The published window frame is the
  bar's readiness evidence; until Render publishes one, the column has no bar. The
  bar's rectangle itself no longer depends on that frame's width, height, or
  horizontal position.
- **Reveal and bar visibility are different guarantees.** Focus reveal now brings a
  fitting complete slot into view. If the slot exceeds the viewport, the existing
  edge-flush rule still cannot show all of it, and ordinary horizontal scrolling
  may move the bar out of view. There is no permanent bar-visibility priority.
- **Scroll direction on hardware.** The bar treats a positive `AppKit`
  `scrollingDeltaY` as "band moves down" (offset decreases), matching a flipped
  view; the feel is untested on hardware.
- **Unused accessor cleanup.** `ColumnExtent::content_width`/`side` were removed
  because nothing outside tests read them; if a future caller needs them they
  should be added back with a real consumer.
