# 0049. The Column Tabs bar floats outside column layout

- Status: Superseded by [0053](0053-column-tabs-bar-is-content-sized-inside-column.md)
- Date: 2026-10-29
- Supersedes the bar geometry of
  [0045](0045-column-tabs-bar-is-additive-side-chrome.md) (a side bar that
  widened the column), the reveal geometry of
  [0047](0047-focus-reveal-targets-column-extent.md) (a reveal that targeted
  `content + bar`), and the geometric half of
  [0048](0048-column-tabs-bar-defaults-and-icon-centering.md) (a vertical-only
  bar). It keeps 0048's centering rule and 0045's ownership split: Spool decides,
  `AppKit` draws.

## Context

ADR 0045 made the Column Tabs bar **additive side chrome**: the column reserved
`bar_width` next to its window content, so `column_extent = content_width +
bar_width` became the thing column positions, the strip's total width, its
horizontal scroll bounds and every focus reveal measured. Four costs came with
that:

- **Every geometry reader had to know about the bar.** Column positions, the
  width budget, the scroll range, reveal targets, the Tabs command target, and the
  diagnostic snapshot each carried a `bar_width`/`extent` pair. A column's
  placement was split into a "slot" edge and a "content" edge, and readers that
  took the wrong one were only a test away from being wrong.
- **A focus reveal could never be a content reveal.** Revealing `content + bar`
  meant a column that fit could be pushed until its bar was visible, and a column
  that did not fit had to choose an edge for a rectangle the user never asked to
  see.
- **A bar could not be tested independently.** Any change to the bar's look
  (thickness, side, length) changed the layout of every later column, so a purely
  visual preference was also a structural edit.
- **The scarce axis was spent on chrome.** Columns are narrow and tall. Reserving
  a 28pt lane beside 400pt of content costs 7% of the strip for a control the user
  only needs while looking at that column.

## Decision

### 1. The bar is a floating component, and the column is its content

`place_tabs_bar(content, preferences) -> TabsBarPlacement` is still the one pure
function that produces the bar's rectangle, and it still returns the content
rectangle unchanged. What changed is what the content rectangle *means*: it is the
whole column. A column's width, its position, the strip's total width, the
horizontal scroll range and every focus reveal read it and nothing else.

The bar takes no width and no height from any column. It contributes nothing to a
column extent, because there is no longer a bar-inclusive extent: `column_extent`
and `content_width` are the same number, and `LayoutStrip` no longer stores a bar
width or a bar side at all.

### 2. A bar may cover anything, and nothing avoids it

A floating bar is allowed to overlap another column's window, a padding band, a
gap, a strip edge, or the screen edge. Spool does not move, pad, shrink, or scroll
anything out of the bar's way. If a user wants the bar to have room, that room is
the user's own `window padding`, column gap, or `column_tabs.bar_offset` decision.

This is the deliberate trade for removing the coupling in §1: the bar's visibility
is no longer something the layout guarantees. A bar can be clipped by the screen
edge, and a focus reveal brings the column's content into view without promising
that the bar beside it is also on screen.

### 3. Four sides, each with its own axis

| `bar_position` | Bar shape | Icon flow | Length follows | Offset direction |
| --- | --- | --- | --- | --- |
| `left` | `bar_thickness` wide | down y | column height | negative x |
| `right` | `bar_thickness` wide | down y | column height | positive x |
| `top` | `bar_thickness` tall | across x | column width | negative y |
| `bottom` | `bar_thickness` tall | across x | column width | positive y |

`bar_length_ratio` scales the bar along that edge (0.1-1.0), `bar_alignment`
(`start`/`center`/`end`) places the shortened bar along it, and `bar_offset` moves
the bar outward in points; a negative offset overlaps the content on purpose.

The icon band follows the same axis. `BarStack` is orientation-aware: one square
cell per item, `bar_thickness` on both edges, `icon_spacing` between cells, the
group centered when it fits, and a clamped scroll of
`max(0, stack_length - bar_length)` when it does not. Drawing, tooltip rectangles
and click hit-testing read that one structure, so a click is resolved by the
pointer's y for a `left`/`right` bar and by its x for a `top`/`bottom` one.

### 4. Configuration

```lua
column_tabs = {
  bar_position = "left",   -- left, right, top, bottom
  bar_thickness = 28,      -- 16-72 points, perpendicular to the column edge
  bar_length_ratio = 1.0,  -- 0.1-1.0 of the column edge it follows
  bar_alignment = "center",-- start, center, end along that edge
  bar_offset = 0,          -- points outward; negative overlaps the content
  icon_size = 16,          -- 6-48 points, and it must fit inside bar_thickness
  icon_spacing = 0,        -- points between two icon cells
  corner_radius = 6,       -- points
}
```

`bar_width` and `bar_height` are gone and are rejected by name, because both
described reserved space a column no longer reserves. Sibling keys stay strict:
an unknown key rejects the whole table and the last working configuration stays
live.

### 5. What still does not change

- The mode decision ([0044](0044-column-mode-is-one-decision-with-one-override.md))
  is untouched: only a Tabs column publishes a bar.
- One icon per logical window item, the active highlight, the hover tooltip, the
  click that selects an item and raises its representative, and the click
  validation against plan generation all keep their existing behaviour.
- A bar reload republishes the overlay in the same frame. It does not reproject
  any column, because it changes no column.

## Consequences

- A bar is now purely presentational: changing its side, thickness, length,
  alignment or offset cannot move a window, resize a column, widen the scroll
  range, or change a reveal target.
- `column_extent`, `ColumnExtent`, `ColumnPlacement::slot_left`,
  `bar_width`, `bar_side` and `TabsBarSuppressed::NoBarWidth` are removed. The
  only suppression reasons left are genuinely undrawable ones:
  `NoBarThickness`, `NoBarLength`, `NoContentExtent`, `Unrepresentable`.
- `top` and `bottom` bars are now first-class, which the additive model could not
  express without taking height from the window.
- A bar may be invisible, clipped, or on top of content. That is a configuration
  question for the user, not a layout bug, and the next bar work (hover, pressed,
  colour) does not have to revisit it.
