# 0037. One reveal request, one target, one clamped write

- Status: Accepted
- Date: 2026-10-28
- Implements the first slice of A1 in
  [rule-redundancy-audit-2026-10-27](../reviews/rule-redundancy-audit-2026-10-27.md).
  It keeps every rule
  [0034](0034-click-intent-owns-reveal.md),
  [0035](0035-one-reveal-one-target.md) and
  [0036](0036-active-visible-space-gates-reveal.md) established: a click still
  owns reveal without a confirmed focus, a target still comes only from the
  published projection, and a confirmed focus still reveals only in the Space the
  user can see. It changes no position-mode semantics, no animation parameter, no
  Stack/Tabs presentation, and no focus-confirmation rule.

## Context

"Where the strip rests" had one state (`StripOffset`), one documented writer
(`set_strip_offset`) and **eight** places that decided a value for it:

| Decision point | Target derivation |
| --- | --- |
| `autocenter_window_on_focus` | `placement_offset` from the published projection |
| `scroll_strip_after_layout_change` | `placement_offset`, or a clamp with nothing focused |
| `reshuffle_layout_strip` | `placement_offset` |
| `ensure_visible_in_strip` | its own geometry: `LayoutPosition + Position`, clamped to the viewport |
| `reveal_focused_window` | `placement_offset` |
| `prescroll_follow_target` | `placement_offset` (a copy of `autocenter` minus the visibility gate) |
| `Operation::Snap` | a bare offset, written unclamped |
| `Operation::Center` | a bare offset, written unclamped |

Four viewports answered the same question: `ActiveDisplay::viewport`,
`Display::viewport` of the strip's own display, and the native topology's attached
display. Three copies of the same `ActiveMarker::is_added()` expression guarded
the activation frame, so "the arrival frame writes nothing" was a rule to
reconstruct from three places.

The consequences were observable, not theoretical:

- `ensure_visible_in_strip` read `LayoutPosition`, so during a tile restore it
  could aim the strip at the parking-era sliver; the fix was an ordering patch —
  `finish_restore` last in the chain plus `Without<RestoringTile>` filters — around
  a derivation that should not have read that value at all.
- `Snap` and `Center` bypassed the clamp every other writer uses, so a command
  could park the strip outside the mode's range.
- Two passes revealing the same column in one frame could each derive a target.
  `visible` is the one mode that reads the offset it replaces, so for a column
  wider than the viewport it answered "right edge flush" from one offset and
  "left edge flush" from the other: one intent, two animations.

## Decision

**A caller states a reveal request. One function derives the target, from the
published projection and the strip's own viewport. One function clamps, and one
function writes.**

### 1. A request carries purpose and mode, never geometry

`scroll::RevealRequest` holds the window, the strip geometry it replaces, a
`RevealReason` (`ConfirmedFocus`, `SpaceArrival`, `StructuralChange`,
`SpaceFollow`, `Command`, `EnsureVisible`) and a `RevealMode`. The reason records
the caller's purpose for tracing; it is never read back and it creates no state.

`RevealMode` has exactly two shapes:

- `Position(mode)` — the configured position mode decides, including the
  minimum-shortfall `visible` form a click and an `EnsureVisibleMarker` use.
- `Anchor { screen_x }` — a command named the screen x the window's content left
  edge should take. `Snap` clamps the window into the viewport and anchors there;
  `Center` anchors the centered window. The anchor subtracts the placement's
  `content_left` (which already includes a left-side bar offset), while the
  write is bounded by the complete column extent. They are two anchors of one
  writer, not two writers, and neither may be rewritten into the shortfall form.

### 2. One target, from the published projection and one viewport

`scroll::apply_reveal` is the only place a reveal computes a target. It reads
`LayoutStrip::published_column_positions` (ADR 0035), so a column whose width the
render has not published has no target and the strip stays where it is. It reads
one viewport — the display that owns the strip, via the strip's `ChildOf`
(`scroll::strip_viewport`) — so the active display's viewport and the native
topology's attached display stop being additional sources.

A target is stable under re-derivation: running the same request twice produces
the same offset. The anchor modes are absolute and already stable; `visible` is
made stable for a column that cannot fit the viewport by keeping an offset that
already presses one of that column's edges against the viewport, since both such
offsets are "as visible as this column can be". Re-deriving cannot then move the
strip to the other edge in the same frame.

### 3. One clamped write, and the write gate is the deduplication

`scroll::set_strip_offset_clamped` is the only place the mode's range is applied,
and `set_strip_offset` is still the only function that writes `StripOffset`.
Gestures enter the clamped write with their displacement; reveals enter it with
their derived target; a structural change with nothing focused enters it with the
offset it already holds. No `Commands::set_strip_offset` call remains outside
this path, so `Snap`/`Center` are inside the same range as everything else.

The write is gated on the value it would write, so a second pass that derives the
same target writes nothing and queues no `RepositionMarker`.

### 4. The activation frame is one predicate

`scroll::strip_activation` answers `Waiting`, `Arrival` or `Settled`. The
structural, reshuffle and ensure-visible passes match on it instead of repeating
`ActiveMarker::is_added()`, and each states only what its own failure means: a
structural pass skips the arrival frame, and an `EnsureVisibleMarker` waits for its
Space and is not consumed.

## Consequences

- Eight decision points become one entry with six named reasons and two modes;
  four viewport sources become one; three guard copies become one predicate; two
  unclamped writes are gone. The gestures remain a caller of the same clamped
  write, not a second rule.
- The `RestoringTile` ordering patch is retired: `ensure_visible_in_strip` no
  longer reads `LayoutPosition`, so both `Without<RestoringTile>` filters are
  removed and `finish_restore` no longer has to be last in the chain. The
  regression suite passes with `finish_restore` before the placement passes.
- `Snap`/`Center` now write only when the anchored target differs from the
  retained offset. An anchored command that asks for the place the strip already
  rests at no longer queues a redundant animation. Their targets are clamped into
  the configured mode's range, which the tests pin.
- A reveal that cannot derive a target (unpublished column, unrepresentable
  offset) writes nothing and traces why; it no longer has a private geometry to
  fall back to. `Windows::size` and `Windows::layout_position` lost their last
  caller and were removed, so a future caller cannot reintroduce a read of the
  transient layout position through them.
- A column wider than the viewport keeps an edge-flush offset instead of jumping
  to the other edge when a second pass re-derives. This is the one behavioural
  change in the `visible` mode's *unrepresentable* case; every representable case
  is unchanged.

## Alternatives

- **Keep `ensure_visible_in_strip`'s own geometry and only route the other seven
  points through a helper**: rejected. It is the derivation that reads the
  transient `LayoutPosition`, which is why the restore ordering patch existed.
- **Make `Snap`/`Center` ask for `Position(visible)`**: rejected. A command names
  an anchor; a shortfall would silently stop honoring the requested place whenever
  the window was already partly visible, which is a different question.
- **Make `visible` canonical by always choosing one edge for an oversized
  column**: rejected here. That is a `PositionMode` semantic owned by
  [ADR 0014](0014-position-mode-and-strip-offset-state.md) and changing it would move
  strips that are already as visible as they can be. Keeping an existing
  edge-flush offset is the narrowest rule that makes one intent one target.
- **A frame debounce or a "last writer wins this frame" flag**: rejected for the
  same reason as in 0035 and 0036. It hides a second target behind state instead
  of making the derivation stable.
