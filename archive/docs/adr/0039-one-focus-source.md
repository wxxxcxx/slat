# 0039. One focus source says why focus moved

- Status: Accepted
- Date: 2026-10-29
- Implements A3 (P1) in
  [rule-redundancy-audit-2026-10-27](../reviews/rule-redundancy-audit-2026-10-27.md).
  It keeps every rule
  [0034](0034-click-intent-owns-reveal.md),
  [0035](0035-one-reveal-one-target.md),
  [0036](0036-active-visible-space-gates-reveal.md) and
  [0037](0037-one-reveal-request-one-target-one-writer.md) established: a click
  still owns reveal without a confirmed focus, a target still comes only from the
  published projection, a confirmed focus still reveals only in the Space the user
  can see, and a migration still reveals nothing. It changes no animation
  parameter, no position-mode semantics, no Stack/Tabs presentation, and no
  focus-confirmation rule.
- Amended by
  [0055](0055-a-pointer-press-is-not-answered-with-a-synthesized-click.md), which
  adds one more consequence of the source, on the native focus path rather than
  on a confirmation reader: a request the pointer itself started posts no
  synthesized click.
- Amended by
  [0056](0056-an-arrivals-focus-is-a-request-not-an-observation.md), which adds
  `Arrival` as a sixth source: a window that arrives with focus intent submits a
  request instead of synthesizing the platform observation that would be dropped
  when the platform has not answered yet.

## Context

Two module-scope resource fields answered the same question — "did the pointer
produce this focus change?" — under two names:

| Role | Before |
| --- | --- |
| written together | `mouse_moved_trigger`: `set_skip_reshuffle(true)` and `set_ffm_flag(Some(window.id()))` in the same two statements |
| written to clear | `front_switched_trigger`: both cleared when a front switch moved focus without the cursor |
| cleared by an observer | `maintain_focus_singleton` (`On<Add, FocusedMarker>`): `ffm_flag` cleared unconditionally, `skip_reshuffle` cleared only when `ffm_flag` was already `None` |
| read to suppress a reveal | `autocenter_window_on_focus`, and `prescroll_follow_target` for a Space follow |
| read to suppress a pointer warp | `mouse_follows_focus` (both fields, in one condition) |
| read as a de-duplication gate | `mouse_moved_trigger` itself |

The two fields had **different lifetimes**, and neither lifetime was a design
statement. `ffm_flag` was cleared by the next focus marker; `skip_reshuffle` only
survived that marker when `ffm_flag` was still set, so its validity was
"until the next focus marker that was not the hover itself" — a property of Bevy's
deferred command application, not of the hover. A reader could not say which
consequence it meant: both fields fed conditions that read like
`!skip_reshuffle() && ffm_flag().is_none_or(...)`, and adding a third consequence
would have meant a third flag with a fourth lifetime.

`FocusCoordinator` already owned the material: it admits every focus request with
a target, an intent kind and an outcome, and it records the confirmation each
request produces ([0036](0036-active-visible-space-gates-reveal.md) already reads
the request there). What it lacked was *who asked*, so the two flags were
carrying that answer outside the coordinator.

The name `FocusSource` is taken: `crate::events::FocusSource` says which evidence
path reported an observed focus change (`ApplicationFrontSwitch`,
`AccessibilityWindow`, `AccessibilityUiElement`, `StateSync`, `Retry`,
`Internal`). That is a different question from "who asked for this change", so the
new value is `FocusRequestSource` rather than a second meaning for one name.

## Decision

**A focus request carries its source, decided once where the request is made, and
each consequence is a named predicate on that source.**

```rust
enum FocusRequestSource {
    PointerHover,      // focus_follows_mouse moved focus onto the window under the cursor
    PointerClick,      // a pointer button went down on the window
    Command,           // a keybinding's action, an IPC command, a script, a Tabs selection
    AutomaticRestore,  // the layout restored focus by itself
    Native,            // the platform moved focus with no Spool request behind it
}
```

### 1. One field, decided at the request, carried by the confirmation

`FocusWindow` carries a `source` instead of a `FocusRequestKind`. Admission stores
it on `FocusRequest` and derives the intent classification from it
(`FocusRequestSource::request_kind`), so a request cannot be an automatic restore
and an explicit intent at the same time: the mapping exists in exactly one place.

`FocusCoordinator` writes `confirmed_source` when it accepts
`FocusSignal::Tracked`, from the request that names that window, and
`FocusRequestSource::Native` when no Spool request names it. `FocusSnapshot`
exposes it as `confirmed_source()`. The confirmation is therefore a fact the
coordinator already had to record — a reader on the frame the focus marker moves
asks what the confirmed change was, not what the last request was.

The five sources are the call sites, one for one:

| Source | Call site |
| --- | --- |
| `PointerHover` | `mouse.rs::mouse_moved_trigger` → `SpawnCommandsExt::hover_focus_entity` |
| `PointerClick` | `mouse.rs::mouse_down_trigger` → `SpawnCommandsExt::click_focus_entity` |
| `Command` | `SpawnCommandsExt::focus_entity` (commands, navigation, Tabs selection, native Space command) |
| `AutomaticRestore` | `SpawnCommandsExt::restore_focus_entity` (Space restore, withdrawn window returning, scroll inheritance) and the native follow completion in `native_space.rs` |
| `Native` | written by the coordinator when no request names the confirmed window: Cmd-Tab, an application taking activation, a click on a native surface Spool does not manage |

### 2. Each consequence is a named predicate, not a flag combination

| Reader | Question | Answer |
| --- | --- | --- |
| `autocenter_window_on_focus` | may this confirmation move the strip? | `confirmed_source().allows_reveal()` |
| `prescroll_follow_target` | same, for a cross-Space follow | `confirmed_source().allows_reveal()` |
| `mouse_follows_focus` | may the pointer be warped onto this window? | `confirmed_source().allows_pointer_warp()` |
| `mouse_moved_trigger` | is a hover focus still in flight? | `FocusSnapshot::hover_focus_in_flight()` |

`PointerHover` is the only source that answers `false` to the first two: the
pointer is what moved, and it is already on the window. Every other source
answers `true` to both, which is what the two flags said between them.

`AutomaticRestore` answers `true` to `allows_reveal()` and still reveals nothing.
That is not a contradiction: the *source* says a reveal is permitted for this
class of focus change, and the *request kind* says this particular change is a
migration ([0036](0036-active-visible-space-gates-reveal.md)). ADR 0036 keeps
reading the coordinator's request for that second question.

### 3. The two resources, the clearing observer, and the clearing write are gone

`SkipReshuffle`, `FocusFollowsMouse`, the `GlobalState` methods that read and wrote
them, the `maintain_focus_singleton` observer that existed to clear them, and the
two clearing writes in `front_switched_trigger` are deleted.
`GlobalState` is now `initializing()` only.

A front switch that moves focus without the cursor needs nothing cleared: no Spool
request names that window, so the coordinator records `Native`, which reveals and
may warp like any ordinary focus change. That is the behaviour the deleted
`set_skip_reshuffle(false)` was producing by hand.

### 4. What the confirmation records is the last *confirmed* source

`confirmed_source` is rewritten on every accepted `Tracked` observation, from the
request that names that window. A confirmation the platform produces while a
request for another window is still awaited records `Native` — the user did not
choose that window, but the source axis is not what says so; the request's pending
state does, in `settles_instead_of_intent` ([0036](0036-active-visible-space-gates-reveal.md)).
This keeps the two questions separate instead of deriving one from the other.

## Consequences

- One value answers "why did focus move here". `grep` for the retired resource
  names finds nothing in `src/`, and `tests/focus_source.rs` asserts that on the
  tree rather than on a list of files.
- The hover lifetime is explicit: it ends when the focus change it describes is
  replaced by another confirmed change, not when a marker happens to be added.
- A consequence that only some sources want is now a method with a name. A future
  "do not count this focus as a user intent" rule adds a variant and a predicate
  instead of a third flag with a fourth lifetime.
- The activation diagnostics report `source` (`pointer_hover`, `pointer_click`,
  `command`, `automatic_restore`, `native`) and, beside it, `intent`
  (`explicit`/`automatic`), so an operator reading `spool session inspect` sees
  both the origin and the classification instead of one string for two facts.
- Nothing is time-based and nothing expires. There is no hover state to clear and
  no frame window to tune.

## Alternatives

- **Keep both resources and make them agree**: rejected. They were written by the
  same two statements, so they could not disagree in the direction that mattered;
  the cost was a second name with a second lifetime, not a missing check.
- **Put the source on `ObservedFocus::Tracked`**: rejected. That enum is the
  evidence-strength classification (`FocusSignal`'s seven states), and a native
  observation carries no source of its own; the coordinator decides it from the
  request it admitted. Adding a payload to `Tracked` would have made the observer
  of a native signal responsible for a decision it cannot make.
- **One boolean flag for "the pointer did it"**: rejected. It is the shape being
  removed. Two consequences need two predicates so that a third consequence is a
  method rather than a second boolean combined with the first at the call site.
- **Reuse `events::FocusSource`**: rejected. It answers which evidence path
  reported an observation, and several of its variants describe changes no request
  produced. Overloading it would make `AccessibilityUiElement` and `PointerHover`
  look like values of one axis.
- **Derive the source from `FocusRequestKind`**: rejected, it is the wrong
  direction. `Explicit` covers a click, a command, a hover and a native
  confirmation, and only the hover must suppress the reveal. The classification is
  a summary of the source, so it is derived from it.
