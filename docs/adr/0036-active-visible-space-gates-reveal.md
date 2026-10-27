# 0036. A confirmed focus gates state, the active visible Space gates the reveal effect

- Status: Accepted
- Date: 2026-10-27
- Adds the third target filter to
  [0035](0035-one-reveal-one-target.md): 0035 removed the two *structural*
  targets, and this record removes the one that came from *focus*. A confirmed
  focus still updates state on any Space; only the active display's active Space
  may write a reveal, and only an explicit intent may ask for one. It changes no
  animation parameter, no position-mode semantics, no Stack/Tabs presentation, no
  window-insertion rule, and no focus-confirmation rule.

## Context

Returning to a Space still twitched after [0035](0035-one-reveal-one-target.md),
and the real machine pinned the shape of it. With `visible_space_id=4`, a click
on the Bar switched to Space 1:

```text
08:00:21.004  scroll_into_view: strip 72v0 offset 4 -> -1087   (Space 1, still hidden)
08:00:21.589  scroll_into_view: offset -1087 -> 4              (focus, mid-switch)
08:00:21.602  visible_space_id=1
08:00:21.732  Chrome 30754 (Space 1, third column) confirmed
08:00:21.765  scroll_into_view: offset 4 -> -1087              (a third target)
```

The strip animated `-1087 -> 4 -> -1087`. It was not the same target rewritten:
`StripOffset` has one writer and every write is gated on the value it would
write, so a repeat is a no-op. It was two *different* targets for one intent, and
the first one was written on a Space the user could not see yet.

`autocenter_window_on_focus` was the first writer. It is
`Added<FocusedMarker>`-gated and lives in `PostUpdate`, so 0035's
activation-frame guard — which is about the *structural* pass in `Update` —
never covered it. Its strip lookup was

```rust
strips.iter().find(|(_, strip, _)| strip.contains(entity))
```

over every strip in the world, gated only by `active_display.active_strip()`
being the *tabbed* strip. So any focus change anywhere — including a Space that
is hidden, or a visible Space of a display the menu bar is not on — scrolled that
strip. The same arrival then produced the third write through
`reshuffle_layout_strip`, which a *duplicate* focus observation re-triggers.

macOS confirms focus without asking which Space is on screen (0035 relies on
that: a returning Space's focus is confirmed before the slide finishes), so the
confirmation is not the bug. Writing a native effect for it was. But the
opposite over-correction is also wrong: when the user clicks a window in another
Space to come back, that click is a location intent, and the strip must end up
showing the clicked column.

## Decision

**A confirmed focus gates state; the active visible Space gates the reveal
effect; and only an explicit intent asks for one.**

### 1. Only the active display's active strip is a reveal target

`autocenter_window_on_focus` resolves the strip **by entity**:

```rust
let strip_entity = active_display.active_strip_entity();
let Ok((_, strip, strip_offset, arriving)) = strips.get(strip_entity) else { return };
if !strip.contains(entity) { return; }
```

`ActiveDisplay::active_strip_entity()` is the strip carrying
`ActiveWorkspaceMarker`, which `reconcile_native_spaces` projects from the active
display's `visible_space`. It answers "active display" and "visible Space" in one
read against one writer, so the reveal cannot disagree with the Bar, the
selection memory, or the structural pass about which Space is showing.

Matching by entity replaces the `contains(entity)` search. That search is the
defect: it answers "which Space holds this window", never "is that Space on
screen", and a hidden Space holding the window is a perfectly good answer to the
wrong question.

### 2. A Space that has just arrived is settling, and settling reveals nothing

The focus a Space comes back with is state, not a request: the user chose the
*Space*, not a window, so the strip keeps the offset it was left at. The one
marker writer (`reconcile_display_space_projections`) inserts
`ArrivalFocusSettling` on the strip in the same command that gives it
`ActiveWorkspaceMarker`, so "this Space just became the active one" is one state
with one writer and no handover detection anywhere else.

While that marker is present, the two *focus-driven* reveals stand down:
`autocenter_window_on_focus` and `reshuffle_layout_strip` (the pass a duplicate
focus observation re-triggers). Neither writes an offset, so the intended focus
of an arrival cannot move the strip — however many focus confirmations macOS
sends for it, and whatever order they arrive in.

It ends on the first thing that says the arrival is over:

- an explicit reveal intent that names no window of its own — the
  `EnsureVisibleMarker` a keyboard change or a command asks for — removes it, so
  the next ordinary focus change reveals again;
- a click that crossed Spaces parked its target (below); that window's own
  confirmation ends the arrival and writes nothing, because the click owns the
  target;
- the Space stops being the active one.

The **structural** reveal is untouched. 0035 already says the activation frame
is not a structural reveal frame, and a later structural change (a width landing,
a column added) re-derives the confirmed focus as it always did. Gating that too
would have made a returning Space never re-derive its layout.

### 3. A click on a window in another Space parks its intent

A click is the clearest reveal intent there is — the user pointed at the column —
but the effect belongs to the Space that owns the window. `mouse_down` therefore
parks a click that lands in a Space which is not the active one as
`PendingReveal(entity)` **on that Space's strip**, and writes nothing. The
`EnsureVisibleMarker` it inserts for a click on the active strip is unchanged.

`consume_pending_reveal` hands the parked intent to that same
[0034](0034-click-intent-owns-reveal.md) shortfall reveal on the first frame the
strip is the active one, and clears the record. The reveal math stays in one
place, a fully visible column still moves nothing, and the position mode keeps
its anchor. The marker the arrival state watches is the same
`EnsureVisibleMarker`, which is how the click's own confirmation ends the
arrival instead of revealing a second target.

## Consequences

- A pure Space switch writes no offset at all. The captured sequence becomes
  `4 -> 4`: the user returns to the Space exactly as they left it. This is a
  deliberate narrowing of 0035's "the arrival's one reveal" — an arrival that
  nobody asked about has no reveal to make.
- A click into another Space writes exactly one offset, after that Space is
  active, at the column the user pointed at. The alternatives — writing it while
  the Space is still hidden, or letting the arrival's own focus reveal first —
  are the two orders that produced the twitch.
- Ordinary focus changes in the Space the user is working in reveal as before,
  including the position-mode anchor: the arrival state is gone as soon as the
  user asks to see anything there.
- A Space left alone after arriving keeps the arrival state until the first
  explicit reveal intent in it. The cost is bounded and visible: one Space's
  *automatic* focus anchoring waits for the user's first click, keyboard change or
  command there, and its structural reveals do not wait at all.
- A focus change on a display the menu bar is not on no longer reveals there. On
  a real machine the menu-bar display follows the key window, so a click reveals
  on the frame the projection catches up; an automatic focus change that never
  moves the menu bar leaves that strip alone. That is what "visible Space" means
  here: visible to the user, not merely visible on some display.
- Nothing is time-based. There is no debounce and no frame window to tune, and a
  suppressed reveal is a property of the Space's state, not of when the frame ran.

## Alternatives

- **Debounce or ignore a reveal that arrives shortly after an activation**:
  rejected for the same reason as in 0035. It keeps "write an effect for a Space
  that is not on screen" and only hides the second target behind a clock.
- **Keep the `contains(entity)` search and filter by `VisibleNativeSpaceMarker`**:
  rejected. Visibility alone still admits the visible Space of a non-active
  display, and it is a second way to answer a question `ActiveDisplay` already
  answers from one writer.
- **Drop or delay the focus event for hidden Spaces**: rejected. It would remove
  state changes the Space needs when it arrives — the confirmed focus, the marker,
  the selection memory — to fix an effect that only needs filtering.
- **Gate the structural reveal during an arrival as well**: rejected. It makes a
  returning Space stop re-deriving on a width that lands later, which is the
  behaviour 0035's tests pin. The structural pass is a settled-input pass; the
  arrival's own focus is the unsettled input.
- **Reveal the clicked column while its Space is still hidden**: rejected, though
  it produces the right final offset. It is a native effect on a surface nobody
  can see, and it cannot be distinguished from the hidden-Space write this ADR
  removes.
