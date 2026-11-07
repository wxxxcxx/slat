# 0036. A confirmed focus reveals in the Space you can see; a Space switch's own focus migration does not

- Status: Accepted
- Date: 2026-10-28
- Revises the fix this record first shipped. That version carried the arrival as
  a marker on the strip and a click that crossed Spaces as a second marker, with
  three ways to end the first one and a consumer system for the second. The
  behaviour it produced is the behaviour kept here; both markers are gone,
  because a rule that has to be reconstructed from several pieces of state is a
  rule nobody can trace. Also adds the third target filter to
  [0035](0035-one-reveal-one-target.md): 0035 removed the two *structural*
  targets, this record removes the one that came from *focus*. It changes no
  animation parameter, no position-mode semantics, no Stack/Tabs presentation, no
  window-insertion rule, and no focus-confirmation rule.

## Context

Returning to a Space animated its strip three times (`-1087 -> 4 -> -1087`), and
the captured log named all three writers:

```text
08:00:21.004  scroll_into_view: strip 72v0 offset 4 -> -1087   (Space 1, still hidden)
08:00:21.589  scroll_into_view: offset -1087 -> 4              (focus, mid-switch)
08:00:21.602  visible_space_id=1
08:00:21.732  Chrome 30754 (Space 1, third column) confirmed
08:00:21.765  scroll_into_view: offset 4 -> -1087              (a third target)
```

Two of them came from focus, and neither was a repeated target: `StripOffset`
has one writer and every write is gated on the value it would write, so a repeat
is a no-op. They were different *answers to different questions*.

`autocenter_window_on_focus` is `Added<FocusedMarker>`-gated and lives in
`PostUpdate`, so [0035](0035-one-reveal-one-target.md)'s activation-frame guard —
which is about the *structural* pass in `Update` — never covered it. Its strip
lookup was

```rust
strips.iter().find(|(_, strip, _)| strip.contains(entity))
```

over every strip in the world. That answers "which Space holds this window",
never "is that Space on screen", so a focus change on a hidden Space scrolled
that Space's own strip. The third writer was `reshuffle_layout_strip`, which a
*duplicate* focus confirmation re-triggers.

macOS confirms focus without asking which Space is on screen, so the
confirmation itself is not the bug; writing a native effect for it was. The
opposite over-correction is also wrong: when the user clicks a window in another
Space to come back, that click is a location intent, and the strip must end up
showing the clicked column.

The coordinator already knows everything the reveal needs to know, because it is
the one component that admits every focus request and confirms every focus
change: which window was asked for, whether the ask was explicit or automatic,
and which window it has actually confirmed.

## Decision

**A confirmed focus change reveals in the Space the user is looking at. A focus
change the Space switch itself caused is state, not intent.**

### 1. Only the active display's active strip reveals

`autocenter_window_on_focus` resolves the strip **by entity**:

```rust
let strip_entity = active_display.active_strip_entity();
let Ok((_, strip, strip_offset, active_marker)) = strips.get(strip_entity) else { return };
```

`ActiveDisplay::active_strip_entity()` is the strip carrying
`ActiveWorkspaceMarker`, which `reconcile_native_spaces` projects from the
active display's `visible_space`. It answers "active display" and "visible
Space" in one read against one writer, so the reveal cannot disagree with the
Bar, the selection memory, or the structural pass about which Space is showing.

A confirmed focus on any other Space still updates state — the coordinator
confirms it, `FocusedMarker` moves, the selection memory follows — and writes no
offset, because there is no surface to animate.

### 2. A migration is not an intent, and the coordinator says which is which

`FocusCoordinator` already carries the answer: the request it most recently
admitted, with its target, its kind, and the outcome it settled on.
`FocusSnapshot::request()` exposes exactly that, and two shapes are not intent:

- `FocusRequestKind::Automatic` — the layout asked for this focus (a Space
  restoring its remembered focus after a switch). The user chose neither the
  window nor the move.
- A request that is still awaited and names another window — the platform
  lighting a window on its way to the intent's own target. `Explicit` and
  already settled is a past intent, so a later focus change is an ordinary one.

Everything else reveals: an `Explicit` request naming the confirmed window (a
click, a keyboard change, a command, a Tabs raise), and a confirmed focus
change with no request at all (macOS handing focus to a window of the Space the
user is already in).

This is one predicate over one piece of existing state. The focus trigger asks it
once: a duplicate confirmation of the already-focused window is not a focus
change, so it re-derives nothing and `reshuffle_layout_strip` is no longer
reached from focus at all.

### 3. A Space that arrives reveals the intent it already confirmed

The confirmation that came back with a Space can land before the marker moves —
the normal case, since macOS confirms focus before the slide finishes. Its own
frame cannot reveal: the strip was not the active one yet. The frame the Space
becomes the active one therefore reveals the focus it arrived with, once, and
only when an explicit request named that window. An `Automatic` request never
qualifies; that is the Space restoring its own remembered focus.

The reveal itself is the same one the confirmation's own frame would have made,
so a Space that arrives with its focus already where the mode wants it writes
nothing.

### 4. A click writes its own reveal, and waits for its Space

A click is reveal intent in its own right ([0034](0034-click-intent-owns-reveal.md))
and does not depend on the focus rules at all. `EnsureVisibleMarker` is that
intent, and it is only consumed on the active strip: a click that lands on a
window in a Space that is not the active one yet keeps its marker until that
Space is the active one, then makes its one shortfall move. The activation frame
itself writes nothing ([0035](0035-one-reveal-one-target.md)); the marker is
consumed on the first settled frame after it.

## Consequences

- A pure Space switch writes no offset at all: the captured sequence becomes
  `4 -> 4`. The user returns to the Space exactly as they left it, whatever the
  Space's remembered focus is and however many confirmations macOS sends for it.
- A click into another Space writes exactly one offset, at the column the user
  pointed at, and it is written once that Space can be seen — never while it is
  hidden.
- Ordinary focus changes in the Space the user is working in reveal as before,
  including the position-mode anchor.
- A repeated confirmation of the already-focused window no longer re-derives the
  strip. That pass only ever moved the strip when the retained offset had drifted
  off the focus, and it was the third writer in the captured log; the structural
  pass still re-derives on any real layout change.
- A confirmation that arrives *after* a Space has arrived, and that the intent
  did not name, is an ordinary focus change and reveals. Nothing distinguishes it
  from one, because the arrival is not a state the reveal reads — the accepted
  cost of deciding the reveal from the coordinator alone.
- A focus change on a display the menu bar is not on no longer reveals there. On
  a real machine the menu-bar display follows the key window, so a click reveals
  on the frame the projection catches up; an automatic focus change that never
  moves the menu bar leaves that strip alone.
- Nothing is time-based. There is no debounce and no frame window to tune, and no
  reveal state of its own to expire.

## Alternatives

- **Keep the arrival as a marker on the strip, and the crossing click as a
  second marker**: rejected, and this is the reversal this record records. The
  markers worked, but the *rule* had to be reconstructed from a marker's
  presence, its payload, its three end conditions and a consumer system. The
  same three behaviours fall out of one predicate over the coordinator's own
  request, which is the state that already exists to answer "why is focus
  moving".
- **Debounce, or ignore a reveal that arrives shortly after an activation**:
  rejected for the same reason as in 0035. It keeps "write an effect for a Space
  that is not on screen" and only hides the second target behind a clock.
- **Keep the `contains(entity)` search and filter by `VisibleNativeSpaceMarker`**:
  rejected. Visibility alone still admits the visible Space of a non-active
  display, and it is a second way to answer a question `ActiveDisplay` already
  answers from one writer.
- **Drop or delay the focus event for hidden Spaces**: rejected. It would remove
  state changes the Space needs when it arrives — the confirmed focus, the
  marker, the selection memory — to fix an effect that only needs filtering.
- **Gate the structural reveal during an arrival as well**: rejected. It makes a
  returning Space stop re-deriving on a width that lands later, which is the
  behaviour [0035](0035-one-reveal-one-target.md)'s tests pin. The structural
  pass is a settled-input pass; the arrival's own focus is the unsettled input.
- **Reveal the clicked column while its Space is still hidden**: rejected. It is
  a native effect on a surface nobody can see, and the arrival would then correct
  it a frame later.
