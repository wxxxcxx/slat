# 0046. Horizontal overflow does not float; the strip carries it

- Status: Accepted
- Date: 2026-10-28
- Amends the eligibility, column-width, and overflow consequences of
  [0024](0024-tiling-eligibility-floating-and-deck-commands.md).
- Preserves the single sticky-policy owner of
  [0031](0031-tiling-is-the-sticky-policy-owner.md) and the Column Tabs bar of
  [0045](0045-column-tabs-bar-is-additive-side-chrome.md).
- Superseded in part by
  [0049](0049-column-tabs-bar-floats-outside-column-layout.md): the bar floats, so
  the strip's real extent is every column's content width. Eligibility, width caps
  and the "overflow is carried, not floated" rule are unchanged.

## Context

ADR 0024 defined tiling eligibility against the whole usable display viewport
and treated a native minimum above the viewport on **either axis** as
`TooLargeForViewport`. That rule made a standard window with a wide native
minimum float even though the strip is already a horizontally scrollable
surface ([ADR 0017](0017-the-strip-is-a-scrollable-surface.md)). It also forced
the 100% column-width command to reject a lower bound above the viewport.

The product rule is now narrower: only an unshrinkable **height** prevents a
window from tiling. A window may be wider than the display viewport; its column
keeps the true minimum width, and the strip carries the excess. This is not a
new presentation mode or an exception that skips layout. It is ordinary Stack
or Column Tabs geometry whose horizontal extent exceeds the viewport.

## Decision

### 1. Eligibility rejects only minimum height

`TilingEligibility::TooLarge` carries `TooLargeAxis::Height`, not an independent
boolean pair. The horizontal axis still produces `Unknown`, `Conflict`, and
`Unrepresentable`; those remain pending/blocked under the existing rules. A
known horizontal minimum above the viewport is `Eligible`.

When both axes exceed the viewport, the result is
`TooLarge(TooLargeAxis::Height)`. There is no horizontal TooLarge fact to
report. A known height overflow outranks `Unknown` width evidence, while a
horizontal `Conflict` or `Unrepresentable` retains its existing priority.

### 2. Width's viewport cap is soft

`resolve_column_width` computes:

```text
lower       = max(MIN_COLUMN_WIDTH, item minimums)
content_hi  = max(finite item maximums), or the viewport for unbounded content
upper       = max(lower, min(content_hi, viewport_width))
actual      = clamp(current_width, lower, upper)
full_width  = upper
```

The viewport is a soft cap: it limits full width only from above. When
`lower > viewport_width`, `lower` raises `upper`, `actual`, and `full_width`.
The function reports `ConstraintConflict` only for an item interval that is
itself inverted (`min > max`), not because a legal lower bound is wider than
the viewport.

Examples:

| viewport | item interval | lower | upper/full width | actual from 500 |
| --- | --- | --- | --- | --- |
| 900 | min 1000, max 1100 | 1000 | 1000 | 1000 |
| 900 | min 300, max 1200 | 300 | 900 | 500 |
| 900 | min 300, max 600 | 300 | 600 | 500 |

The 100% column-width command targets this resolved upper bound, so it means
"viewport unless the content needs more", not "always the viewport".

### 3. Column and strip geometry retain real widths

A wide window remains in `LayoutStrip` and produces an ordinary frame whose
width honours the column's content extent. `content_width`, `column_extent`,
column positions, the strip extent, horizontal scroll range, and reveal all use
the real resolved width. They must not silently clamp to the viewport.

For a single 1200-point column on a 1024-point viewport, the horizontal offset
range is `[-176, 0]`: offset `-176` reaches the right edge and offset `0`
reaches the left edge. Additional columns extend the range normally.

The Column Tabs bar stays additive side chrome on the same real extent. Its
side and scrolling behavior are unchanged. Focus/position-mode reveal targets the
complete column extent, so a fitting column brings its content and bar into view
together ([ADR 0047](0047-focus-reveal-targets-column-extent.md)). Manual horizontal
scrolling can still move the bar out of the viewport; only the next focus reveal
brings the full extent back into reach.

## Consequences

- A wider-than-viewport standard window no longer floats, produces
  `Floating`, or enters `PendingSize` because of width.
- Diagnostics expose `too_large_axis: "height"` (or null) instead of the former
  axis object; there is no deprecated horizontal alias or dual rule.
- Height overflow remains sticky floating, including when the same item's width
  is also unknown. The known height evidence is sufficient to reject it.
- Inverted intervals, unrepresentable numeric inputs, and unknown evidence keep
  their existing outcomes. They are not relabelled `Eligible`.
- Pure tests cover the three width examples and both width/height eligibility
  priorities; system tests cover membership, frame width, and the full
  left-to-right scroll range. No real-machine verification is claimed.

## Alternatives

- **Keep two-axis `TooLargeAxes` but never set horizontal in production.**
  Rejected: the public type would still advertise an impossible production
  state, and diagnostics would imply a horizontal rejection that the product no
  longer permits.
- **Clamp `content_width` to the viewport and widen only window frames.**
  Rejected: column positions and scroll range would disagree with the frame, so
  the right edge would not be reachable.
- **Treat `lower > viewport` as a conflict.** Rejected: it is precisely the
  case the strip's horizontal scroll exists to carry.
