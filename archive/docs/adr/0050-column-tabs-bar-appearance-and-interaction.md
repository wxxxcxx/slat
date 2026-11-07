# 0050. The Column Tabs bar has its own appearance and pointer interaction

- Status: Accepted; geometry and plate sizing amended by [0053](0053-column-tabs-bar-is-content-sized-inside-column.md)
- Date: 2026-10-28
- Historical: amended the configuration surface of
  [0049](0049-column-tabs-bar-floats-outside-column-layout.md) while that outside
  placement was current. Its appearance and pointer-interaction rules remain;
  [0053](0053-column-tabs-bar-is-content-sized-inside-column.md) supersedes the
  outside geometry and plate sizing. It also keeps the centering and hit-test
  ownership of [0048](0048-column-tabs-bar-defaults-and-icon-centering.md).

## Context

ADR 0049 made the bar a floating overlay: its rectangle is derived from the
column's content and contributes nothing back to the layout. That settled the
geometry but left the bar looking unfinished and feeling unresponsive:

- The plate and the single active highlight were hard-coded `NSColor` values, so
  an operator could place the bar but not style it. A dark plate and one white
  wash do not work over every wallpaper or every colour scheme.
- The only pointer feedback was a title tooltip. Moving the pointer across the
  visible icons changed nothing, a press showed nothing, and there was no way to
  tell which cell a release would activate.
- The icon-to-cell inset was a constant `2` in validation only. Nothing tied the
  validated room to the edge length the surface actually drew, so the two could
  drift apart.
- The tooltip was unconditional. A user who found the titles noisy had no switch
  that did not also remove the icons.

Appearance and pointer feedback are exactly the kind of change ADR 0049 was
written to make safe: they must move no window, resize no column, widen no
scroll range, and change what a click means only when the user really pressed a
different cell.

## Decision

### 1. Configuration gains appearance values and one interaction switch

```lua
column_tabs = {
  bar_position = "left",
  bar_thickness = 28,
  bar_length_ratio = 1.0,
  bar_alignment = "center",
  bar_offset = 0,
  icon_size = 16,
  icon_padding = 2,              -- room on each side of an icon, inside a cell
  icon_spacing = 0,
  corner_radius = 6,
  background_color = "#0F0F0F8C",-- the bar plate
  active_color = "#FFFFFF38",    -- the active item's fill
  hover_color = "#FFFFFF24",     -- the icon under the pointer
  pressed_color = "#FFFFFF40",   -- the icon being pressed
  tooltip = true,                -- show the window title on hover
}
```

Every colour is an `#RRGGBB` or `#RRGGBBAA` value parsed by the shared
`util::Color` reader. A malformed colour rejects the whole table at load time,
so the last working configuration stays live. The table stays strict: unknown
keys are errors, and the removed `bar_width`/`bar_height` are still rejected by
name.

`icon_padding` is finite and non-negative, and
`icon_size + 2 * icon_padding <= bar_thickness` stays the fit rule that a
configuration must satisfy. The same value drives the drawn icon edge, so
increasing the padding really shrinks the icon instead of only tightening
validation. A cell's rectangle is still the bar's thickness: padding changes the
image inside the cell, never the cell.

### 2. One plan carries appearance, one stack owns cells

`TabsBarPlan` gains `icon_padding`, the four parsed colours, and `tooltip`. The
planner reads them once per frame, so no draw path parses configuration and a
reload that changes only a colour repaints the bars without touching any window,
column, scroll range, or reveal target. `BarStack` remains the only owner of the
visible cells and of the y/x hit test; nothing about the new values can move a
cell.

### 3. Pressed, hovered, active: one deterministic precedence

`BarInteraction` is a pure, headless state machine over item indexes: hovered and
pressed. It reads the same `BarStack` the drawing reads and answers a cell state:

```text
pressed(index) > hovered(index) > active(index) > idle
```

Hover follows pointer movement over a visible cell and clears over blank bar.
A press marks the cell under the pointer; a release produces a click only when it
lands on the pressed cell, so a release on another icon, on blank bar, or after
leaving the bar selects nothing. Leaving the bar cancels both. When a plan is
replaced, or a scroll moves cells out of the band, both indexes are checked
against the new visible slots and dropped when their cell is no longer drawn — an
index never outlives the cell it named.

### 4. AppKit delivers the pointer, and stays non-activating

The existing non-activating panel and view gain one `NSTrackingArea` with
`MouseMoved`, `MouseEnteredAndExited`, `ActiveAlways`, and
`EnabledDuringMouseDrag`, plus `mouseMoved:`, `mouseEntered:`, `mouseExited:`,
`mouseDown:`, and `mouseUp:` selectors. `ActiveAlways` is required because the
panel is never the key window: tracking that depends on key-window state would
never fire. `acceptsFirstMouse:` keeps the first click on the bar without
bringing Spool forward. All of it stays on the main thread; no `AppKit` value
crosses into the ECS, and a click still arrives as the same
`TabsBarClick`/`Action::TabsSelect` with the same generation validation.

`tooltip = false` registers no tooltip rectangles and makes the existing tooltip
owner answer nothing; the click path and the icons are unaffected. The plate and
the three fills use the configured RGBA values with the existing corner geometry.

An enabled tooltip also opts its non-activating `NSPanel` into
`allowsToolTipsWhenApplicationIsInactive`. Spool runs as an accessory
application, and hovering a bar does not activate it; AppKit otherwise suppresses
window tooltips in the background even though the rectangles are registered.
The panel and view are still never brought forward or made key. Every plan
publication removes and re-registers the visible cells' rectangles from the same
`BarStack`, so a title follows its icon and cannot survive a removal or scroll.

## Consequences

- The bar can be made readable against any wallpaper without changing its
  geometry, and pointer movement, presses, and releases now have visible
  feedback.
- `icon_padding` is one number used by validation and drawing, so "fits inside
  `bar_thickness`" means the same thing in both places.
- A click is stricter than before: a release without a press on the same cell no
  longer activates an item. That is the price of showing a pressed state and is
  the behavior the user sees.
- Nothing in the floating contract moves: a reload of any appearance value
  changes no window frame, column position, scroll range, or reveal target.
- Hover state is presentation only. It cannot select an item, focus a window, or
  survive a plan that no longer draws its cell. Current automated coverage is
  limited to the pure `TooltipRegistration` projection: the enabled/disabled
  switch, visible-cell geometry, global title indexing, and title replacement.
  The `NSPanel` inactive-application flag and `publish`'s actual
  `removeAllToolTips`/`addToolTipRect` lifetime are reviewed as AppKit code but
  are not exercised by a headless unit test; the tooltip bubble's appearance,
  registration behavior in a real window server, and AppKit delay still require
  a manual real-machine check.
