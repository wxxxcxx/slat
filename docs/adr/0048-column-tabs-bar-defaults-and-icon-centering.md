# 0048. Column Tabs bars start on the left and center a fitting icon stack

- Status: Accepted
- Date: 2026-10-28
- Narrows the defaults and icon-stack placement of
  [0045](0045-column-tabs-bar-is-additive-side-chrome.md)

## Context

ADR 0045 made the Column Tabs bar default to the right side and stacked its
icons from the top of the bar. The former puts general navigation chrome on the
screen side users usually associate with content, while the latter leaves all
otherwise-unused vertical space below a short icon group. A short stack therefore
looks anchored to the corner rather than centered within its column.

Centering must not change the scrolling contract. An icon group taller than the
bar has no unused space to distribute; anchoring it to the top keeps every icon
reachable by the existing clamped scroll range.

## Decision

- `TabsBarPosition`, `ColumnTabsPreferences::default`, `config/default.lua`, and
  the configuration documentation default to `"left"`. Both `"left"` and
  `"right"` remain valid spellings.
- When the complete icon stack fits in the bar, `BarStack` places it at
  `(bar_height - stack_height) / 2`, leaving equal blank space above and below.
  Each square cell and its icon keep their existing horizontal and vertical
  centering.
- When the stack is taller than the bar, it starts at the top and retains the
  existing `max(0, stack_height - bar_height)` scroll clamp. The fitting/overflow
  choice adds no new state.
- `BarStack` remains the only owner of the group origin, cell size, scroll clamp,
  draw rectangles, tooltip rectangles, and y-to-index hit testing.

## Consequences

- Even and odd fitting stacks share the bar's remaining height equally.
- Scrolling and hit testing read the same centered origin; the blank space above
  and below a fitting group is not clickable.
- Losing enough icons to fit clears the clamped scroll and re-centers the stack.
- An overflowing stack has no unreachable leading gap, and reducing it never
  leaves a stale blank offset.
