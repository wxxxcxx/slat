# 0033. An arriving window opens a column behind the column that had focus

- Status: Accepted
- Date: 2026-10-27
- Reverses the *placement* half of the 2026-10-04 erratum in
  [0010](0010-runtime-state-rebuilt-from-rules.md) and narrows the "one entry,
  always the last column" wording of [WINDOW_POLICY.md](../WINDOW_POLICY.md).
  It changes nothing about [0017](0017-the-strip-is-a-scrollable-surface.md):
  an insertion is still a structure change and the strip still scrolls the
  focused window into view. It changes nothing about Stack, Native Tabs, Column
  Tabs, or column identity: the arrival is always its own new column.

## Context

Every window that entered a strip landed in the last column. The rule was
deliberately narrow and honest about why: a remembered insert index, the focused
column, the column the window left, and the frame the window currently occupies
all require state or a lookup a pure layout should not own. One entry point
(`layout::enter_layout`) called `LayoutStrip::append`.

The cost shows up on a real desktop. A window created with `⌘N` in an
application that is already tiled appears at the far right end of the strip, then
the strip scrolls all the way there to reveal it. The user's attention was on one
column and the new window arrives at the other end of the arrangement, so the
window that just appeared is the window farthest from where they were working.

The rejection of *remembered* placement still stands. What it missed is that one
input is not remembered at all: the focus as it stood immediately before the
arrival, observed in the same frame the arrival is placed. That is an observation,
not a stored index, and it disappears the moment the batch is over.

One complication decides the shape of this ADR. macOS usually focuses a window it
just created **before** Spool observes its first frame, so at placement time the
"currently focused window" is often the arriving window itself. Anchoring on that
would be anchoring on itself. The fact that saves the rule is already in the
system: `triggers.rs` records a tiled window into its Space's focus history only
once that window is in a strip, and explicitly skips a window that just spawned
and holds no strip yet. A still-arriving window therefore has no history entry of
its own, and the newest history entry for the Space is exactly the window it
displaced.

## Decision

### 1. Placement is a structural decision taken by the arrival's caller

`layout::enter_layout(strip, entity, placement)` takes an explicit
`EntryPlacement`:

| `EntryPlacement` | Effect |
| --- | --- |
| `AfterColumn(anchor)` | insert a new single-column directly after the **whole** column holding `anchor` |
| `LastColumn` | append, the existing behaviour |

The layout layer never reads `FocusCoordinator`. It decides only where a column
goes, from an anchor its caller named, and an anchor that no longer resolves
degrades to `LastColumn` rather than dropping the window.

### 2. The strip owns the insertion itself

`LayoutStrip::insert_after(anchor, entity)` is the one insertion primitive:
it resolves the anchor to a column index, opens a fresh `Column::single(entity)`
directly after it, and grows the structure revision. A window already in the
strip is never inserted twice; it reports the column it is already in, exactly as
`append` reports no change. The anchor names a column, so a Stack member or a
Native Tab backing member anchors every member of that column, and the anchored
column keeps its members, its selection and its weight.

### 3. `triggers::entry_placement` resolves the pre-arrival focus

Ordered candidates, read in `apply_window_positions` immediately before the
insertion:

1. `FocusCoordinator`'s confirmed focus;
2. its pending focus request;
3. the projected `FocusedMarker` (`Windows::focused`).

If that candidate is the arriving window itself, the candidate is discarded and
the Space's focus history answers instead: `FocusCoordinator::insertion_anchor`
returns the newest record for that Space, and only when that record is not the
arriving window. A window that was already the focus before it re-enters the
strip — the ordinary retile, a window restored to the layout — is the newest
record itself, so nothing was displaced and the window appends.

The candidate must then be a column of **this** strip (`strip.contains`). A
floating window holds no column, a window in another Space is not in this strip,
and a destroyed window is in neither, so all three append. No native focus read
is introduced and no geometry is consulted: ADR 0013's rule that chrome or
geometry never select identity applies to placement too.

### 4. Startup and batches

- `Initializing` or `InitialWindowMarker` appends. Startup restores a whole
  batch in discovery order, and a drifting focus must not reorder it.
- Within one non-startup batch, the first arrival anchors on the pre-arrival
  focus and each later arrival anchors on the arrival the batch already placed.
  Anchoring all of them on the same column would place the second arrival in
  front of the first and invert the order macOS created them in.

### 5. One rule for every entry

`retile_window_trigger` (un-float, restore from minimized/hidden, return to the
layout) used to append directly. It now calls the same `entry_placement` and
`enter_layout`, so the strip has one placement rule rather than two. Native Space
handover keeps its own strip reconstruction; that path rebuilds an arrangement
during a handover and is not an arrival.

### 6. What does not change

- The new column starts from the default width intent (`WidthIntent::InheritConfig`),
  and a native-fullscreen return still overrides it with the absolute width of the
  frame macOS restored.
- The arriving window is focused and revealed by the existing paths: the
  synthesised `WindowFocused` event, the strip reveal driven by the focus change,
  and the existing `EnsureVisible`/reshuffle machinery. No second focus.
- Structure revision growth, column identity, `ColumnState`, membership, and the
  existing observers are untouched.

## Consequences

- The rule needs no new persisted state. Its only input is the focus Spool already
  observes, and its only output is a column index for one insertion.
- The rule cannot invent an anchor. With no observed focus in that Space, the
  arrival appends — the previous behaviour — so an unobserved desktop degrades to
  the old arrangement instead of guessing.
- A Space whose recorded focus is a floating window also appends, because a
  floating window holds no column. Focus on another Space's window behaves the
  same way, by the same `strip.contains` test.
- Placement is now a caller-side decision, so a future caller must pass a
  placement. The `EntryPlacement` type makes that unavoidable at compile time
  instead of defaulting to "last" silently.
- `docs/WINDOW_POLICY.md`, `docs/ARCHITECTURE.md`, and `docs/CONTEXT.md` state the
  new rule; ADR 0010 keeps its dated erratum and gains a second one pointing here.

## Alternatives

- **Remember the focused column index in retained state**: rejected — that is the
  state a declarative, rule-rebuilt runtime deliberately does not keep, and it
  goes stale on every reorder, split and handover.
- **Reuse the slot the window left** (for un-float, fullscreen return): still
  rejected, for the reason ADR 0016 gives: the slot is not a fact about this
  arrival, and a remembered index has to be validated on every use.
- **Anchor on the arriving window's own frame** (nearest column to where macOS
  placed it): rejected — the frame is geometry, and geometry never decides
  structure in this codebase.
- **Ask the platform for the focused window at placement time**: rejected — that
  answer is usually the arriving window itself, and any other answer is a new
  native read the placement path does not need.
- **Insert every arrival of a batch on the same pre-arrival anchor**: rejected —
  it reverses the batch's own order. Appending the tail of the batch would also
  be acceptable and is the fallback the code comments name, but anchoring each
  arrival on the previous one preserves the order macOS created.
