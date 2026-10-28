# 0056. An arriving window's focus is a request, not an observation

- Status: Accepted
- Date: 2026-10-28
- Adds one source to [0039](0039-one-focus-source.md) and keeps
  [0033](0033-focused-column-insertion.md)'s insertion rule and
  [0055](0055-a-pointer-press-is-not-answered-with-a-synthesized-click.md)'s
  synthesized-click rule unchanged.

## Context

When a window arrives and no rule says `dont_focus`, Spool wants that window to
take focus. It expressed that want by synthesizing a platform observation:
`Event::window_focused(new_window)` from the arrival path.

That event is not an intent. `window_focused_trigger` validates it against the
platform at that instant — `confirm_tracked_focus_observation` drops the event
unless the application already reports the new window through
`AXFocusedWindow` — and when it is dropped nothing retries it. The user's next
action then resolves against the *previous* window.

This gap was found while investigating a reported symptom — `alt+minus` /
`alt+equal` doing nothing on a newly opened window — and a harness reproduction
showed it directly: the newcomer was placed in the strip with a usable column
width, the application was frontmost, and `requested` stayed `None` while
`confirmed` stayed on the old window. Supplying the platform's answer in the same
fixture made a width edit succeed immediately (400 → 502).

That symptom turned out to have a different cause, recorded in
[0057](0057-a-stated-column-width-outranks-a-pinned-placeholder.md): the window
was already the confirmed focus on the real machine, and a pinned placeholder was
swallowing the edit. This ADR is therefore **not** the fix for that report. It
stands on the differential below, which the report prompted and which no other
change covers: a request that is never made owns nothing, and the synthesized
observation was the only thing asking.

[0039](0039-one-focus-source.md) already says a request carries who asked, and
`column_width`'s edit path already says the in-flight request owns the command.
An arrival had no request, so it owned nothing.

## Decision

**An arrival that intends focus asks the platform first and requests only when
the platform has not answered.**

- If the application is frontmost and already reports the new window as its
  focused window, the arrival synthesizes the observation exactly as before. The
  ordinary confirmation path records it, and Spool submits no native focus work.
- If the application is frontmost and does not answer yet, the arrival submits a
  focus request with `FocusRequestSource::Arrival`. The request is what makes the
  newcomer the target of commands aimed at it, before the native effect lands;
  the application then learns about the window through the ordinary activation
  path.
- If the application is not frontmost, the arrival keeps synthesizing the
  observation and creates no request, because a request that no front switch will
  ever confirm would stay pending and suppress stacking and Space restoration.

`Arrival` is a sixth source beside the five in 0039. It is an explicit intent
(`request_kind` = `Explicit`), it may reveal, and it may warp the pointer like a
command.

## Consequences

- A window that arrives while the application still reports another window as
  focused becomes the target of the commands aimed at it, without waiting for the
  platform's answer or for the user to click the window.
- The common case costs one extra `AXFocusedWindow` read per arrival and no
  native focus write: an application that already agrees is never asked again.
  That matters because the synthesized click in the key-window path (ADR 0055)
  is exactly what an unnecessary re-ask would inject.
- A background application's arrival still creates no request, so the pending
  suppression that `docs/reviews/focus-policy-2026-09-26.md` records cannot be
  triggered from this path.
- The arrival observation path is unchanged for every other purpose: a window
  that the platform confirms still goes through
  `confirm_tracked_focus_observation`, and `dont_focus` arrivals still restore
  the previous focus.

## Alternatives considered

- **Retry the synthesized observation until the platform agrees.** Rejected: it
  fixes the confirmation but not the ownership. Commands aimed at the newcomer
  in the interval before the platform answers would still resolve to the previous
  window, which is the reported symptom.
- **Always submit the arrival request, platform answer or not.** Rejected: an
  application that already made the window key would receive a redundant native
  focus submission, and the key-window path's synthesized click is the artifact
  ADR 0055 removed for real presses. It also needs a second guard to avoid
  re-asking, which is the check this ADR makes the decision itself.
- **Resolve the command target from the strip's newest member when focus is
  unconfirmed.** Rejected: it invents a second definition of "the window commands
  act on" next to the focus source, and it would silently retarget commands under
  a user who has an in-flight focus request for a different window.
- **Make the width edit bypass the focus target and act on the pointer's window.**
  Rejected: keybindings carry no pointer position, and the same resolution serves
  every other command that names the focused window.
