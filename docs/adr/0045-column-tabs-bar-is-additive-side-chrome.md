# 0045. The Column Tabs bar is additive side chrome

- Status: Accepted
- Date: 2026-10-27
- Supersedes the bar geometry of
  [0026](0026-column-tabs-vs-native-tabs.md) §3 (a full-width bar whose height
  was subtracted from the window viewport) without changing what Column Tabs,
  Native Tabs, or a logical window item mean.

## Context

ADR 0026 gave every Column Tabs column a bar **above or below** its window
viewport and took the bar's height out of that viewport. Three costs came with
that shape:

- **A bar could shorten a window.** The column's items were projected against
  `viewport − bar_height`, so showing the column's own chrome made every item
  shorter. On a display whose usable height only just held an application's
  padded native minimum, the column had to fall back to a bar-less full-height
  presentation (`TabsBarSuppressed::NativeMinimumExceedsContent`) — a
  presentation fallback caused entirely by Spool's own chrome.
- **The fallback was a second geometry rule.** Whether a bar existed depended on
  a window's native minimum height, which is a platform fact about a window, not
  a fact about whether Spool can draw chrome. Two columns of the same width and
  content could therefore differ in whether they showed a bar.
- **A horizontal bar wastes the scarce axis.** Columns are narrow and tall. A bar
  as tall as an icon row spends the column's height on chrome and leaves the
  icons spread across the column's width, which is where the window's content is
  most cramped.

## Decision

### 1. Two widths, one sum

Every column has two horizontal facts:

- `content_width` — the width the column's width intent and window constraints
  resolve to. This is the width of every window frame in the column and it is the
  **only** thing a window's geometry reads.
- `bar_width` — the configured `column_tabs.bar_width`, reserved beside the
  content when the column presents in Tabs mode, and `0` when it presents in
  Stack mode.

Their sum is the column's extent:

```text
column_extent = content_width + bar_width   (Tabs)
column_extent = content_width               (Stack)
```

The extent is what column positions, the strip's total width, and the strip's
horizontal scroll bounds measure. `column_extent > viewport_width` is a legal
column; the strip's horizontal scroll carries it like any other overflow. The bar
never takes width from a window and never takes height from one either: a Tabs
item is projected against the column's full viewport height.

### 2. One value owns the geometry

`LayoutStrip` holds the configured chrome (`bar_width`, side, and the default
column mode) as strip state, published by one sync system from `Config`. The mode
half of the extent is the strip's own mode resolution — the column's override,
else the configured default, else the content-versus-viewport boundary — so the
column's extent and its presentation mode cannot disagree. Every reader
(`render`, column positions, scroll, reveal, the bar overlay, inspection) reads
`LayoutStrip::column_extent`, and no caller re-derives a column's horizontal
geometry from configuration on its own.

The layout arithmetic is one pure function, `column_extent(content_width,
bar_width)`; the bar's rectangle is one pure function, `place_tabs_bar(content,
bar_width, side)`, which returns the content rectangle unchanged and the bar
beside it.

### 3. The bar sits on the side, full height

`column_tabs.bar_position` is `"right"` (default) or `"left"`; the removed
`"top"`/`"bottom"` values and the removed `bar_height` key are rejected at load
time rather than ignored. `right` places the bar immediately after the content,
`left` immediately before it, and in both cases the bar spans the column's full
viewport height. Because the two rectangles come from one function, they are
disjoint by construction: no window is ever drawn under the bar, and no bar can
overlap a neighbouring column.

The bar's rectangle is the **column's**, taken from the same column placement that
positions the windows: its x is the column's content edge plus the strip's resting
offset, its width is the configured bar width, and its y and height are the strip
viewport's own. It is deliberately not the frame of the window in front. A window
narrowed by a native maximum is centred inside its column and a window shortened by
one is centred vertically, and a bar that followed such a frame would sit in the
middle of the column and stop short of the viewport height. The published frame is
readiness evidence only — proof that Render has published this column's content; a
column with no published content shows no bar.

### 4. Icons stack, and the band scrolls

The bar is narrower than any window content it accompanies, so the icons stack
top to bottom, one per logical window item, each occupying a square cell as wide
as the bar. A native tab group still contributes exactly one icon: upper layers
only know `WindowItem`.

When the column holds more items than the bar can show, the bar scrolls its own
icon band. One value (`BarStack`) owns the cell size, the scroll offset, its
clamp, the visible cells, and the y→index hit test, so drawing, tooltip
rectangles, and clicks cannot disagree about where an icon is:

- A scroll on the bar moves the band. It never selects another item, and it never
  becomes a `TabsScroll`/`TabsSelect` action.
- The offset is clamped to `max(0, bar_width × items − bar_height)` before a plan
  is published, so a plan that loses items narrows its own offset instead of
  drawing a blank band.
- A click maps through the same offset: an icon scrolled out of the band is not
  hittable, and a click below the last cell is empty bar.

Reveal targets the complete column extent: a reveal of a fitting Tabs column
brings its content and its bar into view together. This is the same reveal path
and the same `ColumnSlot` used by the scroll range, not a bar-specific mode. A
left-side bar's slot begins at the bar's left edge, so the reveal cannot use the
content's left edge as the column's target. When the extent is wider than the
viewport, the existing `Visible` edge-flush rule exposes a reachable edge rather
than pretending the whole column fits; ordinary scrolling can still carry the bar
out of view, but focus reveal does not deliberately ignore it.

### 5. Only undrawable chrome is suppressed

The native-minimum fallback is gone. The bar no longer competes with a window for
height, so a window's padded native minimum can never suppress it. A column shows
no bar only when the bar itself cannot exist:

- `NoBarWidth` — the configured bar width is not positive (unreachable through
  configuration; a hand-built value can still reach it).
- `NoContentWidth` — the column has no positive content width, so it has no
  content edge for a bar to sit beside.
- `Unrepresentable` — the bar's x coordinate does not fit slot points.

None of these is a `TooLarge` classification, a floating decision, or an intent
edit.

## Consequences

- Showing Column Tabs no longer changes any window's width or height. Switching
  Stack → Tabs widens the column by the bar width and pushes later columns right;
  switching back removes exactly the bar width. Both transitions leave the window
  content width untouched.
- Focus reveal now uses the same complete column slot as layout and scrolling.
  A fitting Tabs column shows both content and bar after the reveal; a left bar is
  reached from its left edge. An oversized extent keeps the existing reachable
  edge rule, and normal scrolling may still move the bar out of the viewport.
- The dead height-suppression path is deleted: `place_tabs_bar` no longer takes a
  viewport rectangle or an item minimum list, `RenderWindow` no longer carries
  `vertical_min`, and `padded_vertical_min` is gone. A column is never kept out of
  Tabs mode by Spool's own chrome.
- `LayoutStrip` stores one more configuration value, so a reload that changes the
  bar's side or width reprojects every visible strip once and every reader sees
  the same new geometry.
- The bar's icon band is a scrolling surface of its own; its offset lives with the
  bar manager (per Space and column) and is dropped when the bar stops being
  published, so a returning bar starts at the top.
- Real-machine verification of the sidebar (icon drawing at 28pt, scroll feel,
  click routing after a scroll, multi-display placement, Mission Control hiding)
  remains open; this decision is covered by pure-layout tests and mock-platform
  system tests.
