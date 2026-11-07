# 0058. A binding matches an input event

- Status: Accepted
- Date: 2026-10-28
- Replaces `swipe.scroll` (its `modifier` and its `step`) and derives gesture
  interception from bindings.

## Context

`spool.bind` matched only keys. Its first argument was a chord
(`"modifier+modifier+key"`), `resolve_chord` turned the last component into a
keycode, and the event tap looked keycodes up in one table.

Meanwhile scrolling and swiping were configured as options:
`swipe.scroll.modifier` decided which modifier turned the wheel into strip
scrolling, and `swipe.gesture.fingers_count` / `swipe.gesture.vertical` decided
which gestures Spool intercepted and what they meant. That is a second, smaller
binding surface with its own matching rules, its own default, and exactly one
meaning per device — and no way to give two fingers, three fingers and four
fingers different purposes.

The two surfaces are the same thing. A keypress, a wheel detent, and a
three-finger swipe are all **input events**; a binding says what Spool does when
one happens.

## Decision

**The first argument of `spool.bind` names an input event, and the handler says
what that event does.**

Events:

- a key chord, exactly as before: `alt+h`, `alt+shift+minus`;
- a scroll event: `scrollup`, `scrolldown`, `scrollleft`, `scrollright` — a wheel
  or a trackpad scroll;
- a swipe event: `swipe3up`, `swipe3left`, `swipe4down` — a trackpad swipe with
  that many fingers (2–5), in that direction.

Handlers:

- `spool.action.strip.scroll` and `spool.action.column.scroll` are **routes**, not
  dispatchable actions. They are marker tables, so a binding can name a surface
  without inventing an action that does nothing when called. A route keeps the
  continuous displacement — smooth scrolling, inertia, `sensitivity`,
  `deceleration` all still apply — and sends it to that surface only: the strip
  folds vertical input into horizontal movement, and the column never falls
  through to the strip.
- any other handler is **discrete**. Movement accumulates per event and direction,
  and the action fires once per configured step, keeping the remainder, so a fast
  gesture produces proportionally more actions than a slow one over the same
  distance. A 30 ms interval cap keeps a continuous trackpad stream from firing at
  the event rate; a mouse wheel's detents are further apart than it.
- the wheel and the gesture path use the same decision, so a scroll event and a
  swipe event mean the same thing about direction.

Configuration keeps only what describes the device and the feel:

- `swipe.sensitivity`, `swipe.deceleration` — the continuous engine's parameters;
- `swipe.step` — the discrete step, `1.0` by default;
- `swipe.gesture.direction` — the sign of the built-in continuous gesture path;
- `swipe.gesture.fingers_count` — the built-in gate for *unbound* gestures, kept
  so an existing configuration still intercepts what it used to. A finger count
  named by a swipe binding is intercepted because the binding asked for it.

`swipe.scroll` is gone: `modifier` is the chord's modifiers now, and `step` is a
top-level `swipe` option.

Movement no binding claims is not Spool's: an unbound wheel scroll belongs to the
application, exactly like an unbound key.

## Consequences

- One bind surface carries keys, scrolls and swipes. A scroll binding cannot be a
  keycode, so it is published to its own registry list; the tap asks for the event
  the chord named instead of a keycode.
- Three and four fingers can mean different things, because the finger count is
  part of the event name rather than a global setting.
- `Event::Scroll` carries a `ScrollRoute`. `Auto` remains the value for movement
  that came from somewhere other than a binding, so the scroll engine still has a
  default route for anything that reaches it that way.
- A route is stated, not inferred: vertical input bound to the strip never reaches
  a column, even when the pointer is over an overflowing one. That is the point of
  binding it.
- Removing `swipe.scroll.modifier` is a configuration break. A script that still
  declares it loads with the key ignored, and its wheel no longer scrolls the
  strip until the movement is bound. This ADR is the migration note.
- The built-in swipe path keeps its phase tracking, `TouchpadDown`/`TouchpadUp`,
  and the scroll suppression that follows a gesture; only the movement decision
  moved.
- Scroll and swipe bindings go through the same reload path as key chords: a
  script reload republishes every list, and no binding survives a failed load.

## Alternatives considered

- **Keep `swipe.scroll` and add an action table for it.** Rejected: it creates a
  second binding surface with its own matching rules, which is what `spool.bind`
  already is.
- **One global finger count.** Rejected by the reporting user: the point of
  binding gestures is that two, three and four fingers can do different things.
- **Only routes, or only discrete actions.** Rejected: a route is the only way to
  keep smooth scrolling for bound input, and a discrete action is the only way a
  wheel can step through windows the way a key does. Both are wanted, and the
  handler is where the choice belongs.
- **One action per scroll event.** Rejected: a trackpad reports movement far more
  often than a user can mean a step. The step accumulator is what makes a wheel
  and a trackpad mean the same thing.
- **Suffix the finger count instead of prefixing it** (`swipeup3`). Rejected: the
  name then reads "swipe up, three", while `swipe3up` reads in the order the user
  performs the gesture.
- **Route by pointer position instead of by name.** Rejected: the pointer is
  already where the user is looking, and "scroll this column" is a decision the
  binding states once rather than a property of where the cursor happens to be.
