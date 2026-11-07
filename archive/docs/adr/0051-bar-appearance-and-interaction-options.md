# 0051. The top Bar's appearance and hover interaction are configuration

- Status: Accepted
- Date: 2026-10-27
- Narrows the drawing constants of
  [0018](0018-floating-centered-bar-panel.md) and the collapse geometry of
  [0003](0003-bar-collapse-leaves-through-the-screen-edge.md). Keeps
  [0008](0008-bar-surface-seam.md): the new values are data the adapter draws,
  never a second decision path. Follows the configuration precedent of
  [0050](0050-column-tabs-bar-appearance-and-interaction.md) for the other bar.

## Context

The top Bar's shape, motion and pointer feedback were settled by prototypes and
then written into the drawing code as literals: the hover wash was
`color(1.0, 1.0, 1.0, 0.14)` at a `6.0` radius, the held press shrank an icon to
`0.86`, the focus fill multiplied `selection_color`'s alpha by `0.35`, the
tooltip appeared after `300ms` behind `0.78` black, the toolbar symbol was
`0.62` of its button, and a collapsed Space's deck exposed each layer by `5`
points. An operator could restyle the pill's plate, border, selection and labels,
but not any of the feedback that the pointer actually touches.

Those values are also the ones that depend on the wallpaper, the display, and
taste: a wash that reads well over a bright window is invisible over a dark one,
and a tooltip that appears after 300ms is impatient on a large display and
lethargic on a small one.

## Decision

### 1. Twelve new keys, every default equal to the shipped drawing

```lua
bar = {
  collapsed_icon_step = 5,             -- deck layer exposure, 1-24
  toolbar_icon_scale = 0.62,           -- symbol size / button width, 0.3-1.0
  hover_color = "#FFFFFF24",           -- hover wash
  hover_corner_radius = 6,             -- 0-20
  press_scale = 0.86,                  -- held press shrink, 0.5-1.0
  selection_fill_opacity = 0.35,       -- focus fill's share of selection alpha, 0-1
  tooltip_delay_ms = 300,              -- hover hold, 0-5000
  tooltip_background_color = "#000000C7",
  tooltip_foreground_color = "#FFFFFF",
  tooltip_corner_radius = 6,           -- 0-20
  workspace_label_min_width = 24,      -- 0-200
  workspace_label_max_width = 120,     -- 0-400, never below the floor
}
```

The colours are `util::Color`, parsed while the table is deserialized, so a
malformed `#RRGGBB`/`#RRGGBBAA` value rejects the whole candidate configuration
and the previous one stays live. The numeric keys are range-checked in
`BarPreferences::validate`; an out-of-range value is an error, not a clamp, so a
known key can never silently do nothing.

The defaults are the literals the code used to hold, spelled as closely as an
`#RRGGBBAA` value can: `#FFFFFF24` is 36/255 = 14.1% white (the previous constant
was 14%), and `#000000C7` is 199/255 = 78.0% black (the previous constant was
78%). Both differences are under one 8-bit step and are not visible; the
convenience of a hexadecimal colour that round-trips through configuration is
worth that sub-step.

### 2. `collapsed_icon_step`, not `collapsed_width`

`BarMetrics` already carried a `collapsed_width: 38.0` field that no drawing path
read, and no single width can describe the deck: the lane is
`(layers - 1) * step + icon_size`, and `icon_size` follows the menu-bar band, so
a fixed 38 would either be dead or change the shipped deck on some bands. The
configurable value is therefore the one number the geometry is actually a
function of — the exposure between layers — and it drives both `collapsed_deck`
and `space_width`, so changing it really moves the deck instead of decorating a
struct. The field was renamed `BarMetrics::collapsed_step` to say what it is.

### 3. Appearance travels in the frame the Bar already publishes

`BarPreferences` gains all the values, `BarMetrics` gains the one the layout
consumes (`collapsed_step`), and `RenderFrame` keeps carrying the whole
`BarPreferences`. `toolbar_icon_scale` is a pure AppKit drawing input, so it
stays in `BarPreferences`/`RenderFrame` rather than acquiring an unread metrics
copy. The AppKit adapter reads the drawing values through pure helpers
(`hover_wash`, `focus_fill`, `press_shrink_scale`, `tooltip_appearance`,
`toolbar_point_size`) that tests can exercise without a screen. Nothing is
parsed per draw: colours were parsed at load, and the numeric clamps are the same
ones validation enforces.

Consequences in the adapter:

- The hover wash uses `hover_color` at `hover_corner_radius`.
- The focus fill multiplies by `selection_fill_opacity`, while the outline and
  the bottom indicator keep the full `selection_color`.
- A held press scales by `press_scale`.
- The tooltip's panel fill, text colour and corner radius are applied whenever
  they change, including while the tooltip is up, so a reload repaints it in
  place.
- Toolbar symbols are re-derived in place at `toolbar_icon_scale` of the button's
  width, floored at an 11pt symbol and never larger than the button. The button's
  view is reused and a scale-only reload keeps its frame and position. A reload
  that changes the Bar's layout, band height or toolbar visibility can still
  recompute that frame.

### 4. Tooltip timing is runtime state, not a constant

`poll_tooltip` reads `tooltip_delay_ms` from the current preferences instead of a
module constant. Zero means the tooltip appears on the first frame the pointer
rests on a target; the hold still restarts on every target change, and dragging,
collapsing or the overview still take the tooltip away.

The shipped hold stays 300ms. An earlier draft of this task specified 450ms as
the default; that would have changed existing behavior for every user in exchange
for no request, so the default is the value the Bar already shipped and 450ms is
one edit away for anyone who wants it.

## Consequences

- Any of the pointer-visible values can be tuned against a given wallpaper and
  display without touching layout code, and every untouched configuration draws
  exactly the Bar it drew before.
- A reload of the purely painted values added here — the hover, press, focus-fill
  and tooltip styling, tooltip timing, and `toolbar_icon_scale` — repaints the
  Bar without changing its panel geometry. `label_font_size` is not in that set:
  the native text measurement feeds the label lane that the layout consumes.
- The Bar layout consumes `icon_size`, `vertical_padding`, `horizontal_padding`,
  `workspace_spacing`, `window_spacing`, `show_workspace_labels`,
  `label_font_size`, the label width bounds, `show_mission_control`,
  `show_desktop`, `collapse_inactive_spaces`, `collapsed_icon_step` when a Space
  is drawn as a deck, and `notch_side` for placement. A reload that changes them
  can therefore change the content width, label reservation, icon and label
  positions, pill width or position, and the toolbar group's origin and rects.
  Even then only the Bar's own panel and chrome change: no desktop window,
  column, or Column Tabs content is moved, resized, or given a different scroll
  range or reveal target from a Bar option.
- The `bar` table rejects unknown keys so a misspelled new option fails the
  whole candidate reload. The retired geometry keys (`height`, `handle_height`,
  `handle_radius`, `embed_in_menu_bar`, `top_offset`, `max_width` and
  `screen_padding`) and the old `workspace_labels` mapping are explicit
  deprecated serde fields whose values are ignored. Every key this ADR adds is
  known, validated and drawn.
- Real-machine acceptance is still unverified: the landed look of the wash and
  tooltip colours over real wallpapers, the re-derived toolbar symbols at unusual
  scales, and the subjective feel of a non-default tooltip hold are manual checks.
  Unit tests cover the plan and the defaults, not what CoreGraphics renders.
