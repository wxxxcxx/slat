# 0047. Focus reveal targets the complete column extent

- Status: Accepted
- Date: 2026-10-28
- Narrows [0045](0045-column-tabs-bar-is-additive-side-chrome.md) where that
  record said reveal targets only window content.

## Context

[0045](0045-column-tabs-bar-is-additive-side-chrome.md) gave Column Tabs a bar
beside the window content and made `column_extent = content_width + bar_width`
the strip's layout and scroll width. Its reveal decision still used only the
content rectangle. A focus reveal could therefore stop with the content fully
visible while the column's own bar sat outside the viewport, even though the
same column's scroll range already treated the bar as occupied space.

## Decision

Every focus reveal targets the focused column's complete extent:
`slot_left .. slot_left + extent`. For a Stack column that is its content. For a
Tabs column it includes the reserved bar; a left-side bar makes the slot begin at
the bar's left edge rather than at the content's left edge.

The change uses the existing reveal path and position modes. There is no
bar-specific reveal mode and no new reveal state. `ColumnPlacement` publishes
`slot_left` and `extent` together, and the reveal/scroll `ColumnSlot` represents
that complete rectangle. `content_left` and `content_width` remain available to
consumers that genuinely need the window content.

If the complete extent is wider than the viewport, it cannot be shown in full.
The existing `Visible` edge-flush rule then chooses a reachable edge and the
clamped range rejects impossible positions. Normal horizontal scrolling can still
move a bar out of the viewport; it has no permanent-visibility priority.

## Consequences

- A fitting Column Tabs column is revealed with its content and its bar.
- Left and right bars use the same geometry, differing only in where the content
  sits inside the slot.
- Stack columns behave as before because their extent equals their content.
- Reveal and `scroll_range` share one slot rectangle, so a later geometry reader
  cannot accidentally target content while measuring extent.
- An oversized Tabs column remains partially visible by construction, with both
  edge-flush positions reachable under their existing rules.

## Alternatives

- **Keep revealing only content and let normal scrolling expose the bar**:
  rejected. Focus already asserts where the user should look; leaving the
  column's own selector outside the viewport splits one column across two
  visibility rules.
- **Add a bar-specific reveal target**: rejected. The column is already one
  occupied slot, and every position mode already applies to it.
- **Pin the bar permanently on screen**: rejected. It would change ordinary
  scrolling and give the bar precedence the column layout does not have.
