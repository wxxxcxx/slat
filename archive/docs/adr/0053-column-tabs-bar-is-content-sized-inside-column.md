# 0053. The Column Tabs bar is content-sized inside its column

- Status: Accepted
- Date: 2026-10-28

## Context

ADR 0049 made the Column Tabs bar a floating overlay outside the column's
content rectangle. That kept layout ownership clean, but it made the bar cover
neighbouring columns and it always occupied a full column edge even when the
column had only two or three icons. Clicking the empty part of that oversized
plate could therefore steal a press from whatever it covered.

The desired interaction is an inside bar, while preserving one important
invariant from 0049: the bar must not participate in column layout. It must not
change a window frame, column width, strip scroll range, or reveal target.

## Decision

### 1. The bar is inside the column, but it is still not layout

`place_tabs_bar(content, preferences, icon_count)` places the plate inside the
column's content rectangle. The returned content rectangle is always the input
unchanged.

`bar_position` selects one inside edge:

| Position | Plate placement | Icon flow |
| --- | --- | --- |
| `left` | content left + `bar_inset` | down y |
| `right` | content right - plate thickness - `bar_inset` | down y |
| `top` | content top + `bar_inset` | across x |
| `bottom` | content bottom - plate thickness - `bar_inset` | across x |

The default position is `right`.

### 2. Icon content determines the plate dimensions

The separate `bar_thickness`, `bar_length_ratio`, and `bar_offset` keys are
removed. The configuration is expressed in content terms:

```lua
column_tabs = {
  bar_position = "right",
  bar_alignment = "center",
  bar_inset = 2,

  icon_size = 16,
  icon_padding = 4,
  icon_spacing = 2,
  bar_padding = 3,

  corner_radius = 6,
  background_color = "#0F0F0F8C",
  active_color = "#FFFFFF38",
  hover_color = "#FFFFFF24",
  pressed_color = "#FFFFFF40",
  tooltip = true,
}
```

The derived measurements are:

```text
cell_size      = icon_size + 2 * icon_padding
plate_thickness = cell_size + 2 * bar_padding
natural_length = icon_count * cell_size
               + (icon_count - 1) * icon_spacing
               + 2 * bar_padding
plate_length   = min(natural_length, available_column_edge)
```

`icon_padding` defines the clickable background cell around an icon.
`bar_padding` is deliberately separate: it is plate space around the icon band,
not part of any one item.

The final icon list is resolved before geometry is calculated. Items that
cannot resolve a representative or application contribute neither a cell nor a
gap.

The clickable cell must be at least 16pt, and the derived plate thickness must
be at most 72pt. Invalid values reject the whole configuration reload.

### 3. Length cap and internal scrolling

The plate grows with its icon band up to the available column edge. When the
natural length exceeds that edge, the plate is capped and the existing internal
icon-band scroll handles the overflow. `bar_alignment` positions a shortened
plate at the start, center, or end of the edge.

### 4. One rectangular panel

The bar remains one non-activating `NSPanel` per column. Pointer hit testing,
tooltip rectangles, hover/pressed state, and drawing all use the same clickable
cells.

The small inter-cell gaps and `bar_padding` still belong to the panel. They do not
select an item, but they are not transparent click-through regions. Avoiding that
minor capture would require one panel per icon or event forwarding and is not
part of this decision.

## Consequences

- An untouched configuration uses a compact right-side bar whose plate size
  follows its icon content instead of covering a whole column edge.
- The outer hit region of the bar becomes the actual icon band plus its plate
  padding. Transparent gaps between icon cells are no longer individually
  clickable.
- The bar can cover the selected column's own window content. That is accepted;
  it is not allowed to change layout or reveal geometry.
- `bar_location`, `bar_thickness`, `bar_length_ratio`, `bar_offset`, `bar_width`,
  and `bar_height` are rejected as configuration keys. There is no silent
  compatibility path because their old meanings cannot map to content sizing.
- A bar can still extend outside the visible viewport when its column itself
  extends beyond the viewport. Reveal targets the column, not the bar.
