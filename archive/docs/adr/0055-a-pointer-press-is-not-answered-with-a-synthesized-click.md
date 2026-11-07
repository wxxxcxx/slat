# 0055. A pointer press is not answered with a synthesized click

- Status: Accepted
- Date: 2026-10-28
- Narrows the consequences [0039](0039-one-focus-source.md) lists per focus
  source, and keeps [0032](0032-unknown-and-undeclared-native-size-evidence.md)'s
  evidence rules untouched.

## Context

Making one specific window key inside an already-running application has no
public API. The private path Spool uses, inherited byte for byte from yabai, ends
in two synthesized event records posted into the target application's event
stream: `bytes[0x08] = 0x01` followed by `bytes[0x08] = 0x02`, with the location
field at `0x20` filled with `0xff`. Those types are `kCGEventLeftMouseDown` and
`kCGEventLeftMouseUp`; the record is, literally, a synthetic left click at an
undefined coordinate. yabai's own source labels the helper `:SynthesizedEvent`
and explains that the records are picked up by event taps registered at the
annotated-session location.

Spool submitted that call on every focus change, including focus that the user's
own pointer press had just caused. A real click therefore reached the
application alongside a second, synthetic press that the user never made and
never released. Applications that pair events defensively ended up holding a
button: the pointer then selected or dragged with no button pressed, and only the
next click cleared it. The reported symptom was "click another window to focus
it, then moving the mouse selects text".

The synthesized click exists for a reason and is not removable outright: a
command, an automatic restoration, or a hover focus has no pointer press behind
it, and there the synthetic click is the only thing that makes the target window
key.

## Decision

The fact that decides whether a synthesized click is posted is **whether a
pointer press is already delivering the key-window change**, and the focus
request already carries it: [`FocusRequestSource::PointerClick`] is the pointer's
own press, every other source is not.

- `focus_without_raise` and `focus_with_raise` take a `FocusDelivery`.
- `FocusDelivery::PointerPress` still activates the application through
  `_SLPSSetFrontProcessWithOptions` — that is process activation, not input — and
  does not post a synthesized click.
- `FocusDelivery::NoPointerPress` posts it as before.
- `reconcile_activation` derives the value from the request's source; no reader
  inspects global button state.

The rule in one sentence: a synthesized click substitutes for a click that did
not happen, so it must never be added to one that did.

## Consequences

- A click that focuses a window of another application no longer injects a
  second press into that application. `AppKit` turns the real press into the
  key-window change by itself.
- Focus that no press caused — commands, Space and window restorations, hover
  focus, and Tabs selections — keeps the synthesized click, because nothing else
  makes the target window key.
- The same-window case stays covered by the earlier guard that made a repeated
  focus request a no-op, so a click on the already-focused window posts neither
  the resign/key record pair nor a synthesized click.
- `AppKit`'s event pairing is not observable from Spool, so the fix cannot be
  proven by unit test. What the tests pin is the decision: a pointer-click
  request declares `PointerPress`, every other source declares
  `NoPointerPress`.
- macOS 14 remains a separate exception: `make_key_window` is skipped there
  entirely to avoid `CGSEncodeEventRecord` aborting on the `0xff` fill.

## Alternatives considered

- **Read the physical button inside `make_key_window`.** Rejected: it makes the
  native path depend on ambient state instead of the request's own record, and a
  submission that lands after the button is released would still inject a press.
- **Defer every native focus submission to mouse-up.** Rejected: it would delay
  programmatic focus for no reason, and it changes when focus becomes visible for
  all sources instead of only removing input that should never have been posted.
- **Stop posting the synthesized click everywhere.** Rejected: without it a
  command cannot make a window of a non-frontmost application key, which is the
  behavior the private path exists for.
