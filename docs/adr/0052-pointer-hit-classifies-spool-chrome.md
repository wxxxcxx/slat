# 0052. Pointer hit-testing classifies Spool chrome before window identity

- Status: Accepted
- Date: 2026-10-28

## Context

The Column Tabs bar is a non-activating `NSPanel` that may float over another
application's window. `AppKit` delivers its first click to the bar's view, but
Spool's global HID event tap observes the same press. The window hit-test used to
skip every surface on Spool's own WindowServer connection and ask again below
it. For a bar over an application window, that turned one click into two
intents: first a `PointerClick` focus/reveal of the covered window, then the
bar's `TabsSelect` focus/reveal of the selected item.

`NonactivatingPanel`, `setBecomesKeyOnlyIfNeeded(true)`, and
`acceptsFirstMouse:` correctly let the panel receive the event without
activating Spool. The defect was downstream of AppKit: the tap's hit test
classified ownership by asking whether the returned window belonged to Spool,
then deliberately discarded the answer.

Not every own-connection surface is interactive chrome. Drag ghosts and tooltip
panels ignore mouse events, and SkyLight can name such a helper while AppKit
gives the press to the window below. Conversely, a click-through helper lower in
Spool's own z-order must not hide the interactive bar above it. "Foreign" versus
"ours" alone is therefore insufficient.

## Decision

The window-manager hit-test seam returns a surface classification:

```rust
enum HitSurface {
    SpoolChrome(WinID),
    ForeignWindow(WinID),
    NoTarget,
}
```

`WindowManagerOS::find_window_at_point` first asks `SLSFindWindowAndOwner` for
the WindowServer candidate. A foreign candidate is a `ForeignWindow`. For a
candidate on Spool's own connection, it consults AppKit's active-space,
front-to-back window list and
`windowNumberAtPoint:belowWindowWithWindowNumber:`. Agreement between SkyLight
and AppKit, or an AppKit target that is also one of Spool's windows, is
`SpoolChrome`. If SkyLight names a Spool surface but AppKit names a foreign
window, the press belongs to that foreign window. If AppKit names no target at
all, the result is `NoTarget`: an own-connection click-through ghost or tooltip
does not become interactive chrome merely because SkyLight saw it.

Every caller treats the classification explicitly:

- pointer hover, mouse-down, the resize-modifier gesture, and column-under-cursor
  scrolling only continue for `ForeignWindow`;
- `SpoolChrome` stops before `FocusSignal`, scroll ownership, `EnsureVisible`,
  focus requests, or layout edits. The chrome's own AppKit control produces its
  normal action afterward. A vertical wheel over chrome is consumed there and
  cannot fall through into horizontal strip scrolling;
- `NoTarget` stops input processing without consuming a wheel gesture or
  inventing a window below it;
- an ordinary `ForeignWindow` hit keeps the existing ADR 0034 click semantics:
  one focus request and one reveal.

This name classifies where a press goes; it does not establish managed-window
identity. It creates no entity, marker, strip membership, or native continuity
evidence. ADR 0013 remains intact.

## Consequences

- A Column Tabs bar press cannot focus, raise, or reveal the window it covers.
  Its `TabsSelect` remains the only focus/raise/reveal intent for that gesture.
- The top Bar and Column Tabs bar share one ownership rule. Callers no longer
  need a panel-specific geometry patch to protect the focus path.
- Click-through helpers correctly fall through, while an interactive Spool panel
  in front of them still owns its pixels. A helper with no AppKit target is
  classified separately and cannot consume an ordinary click.
- The real WindowManager call now performs an AppKit hit query in addition to
  the SkyLight query, on input paths that were already platform reads. The
  classification helper is pure and tested independently.
- The ultimate acceptance still needs a real machine check with the Column Tabs
  bar over another application, because a headless test cannot open and stack
  the actual panels or prove which activation notification WindowServer emits.

## Alternatives considered

- **Keep the covered window's ID and add a "Bar click" focus guard downstream.**
  Rejected: it treats the symptom after ownership was discarded, requires a
  gesture lifetime, and risks suppressing an unrelated focus observation.
- **Return every own-connection window as chrome.** Rejected: SkyLight can name
  a click-through ghost or tooltip while AppKit would deliver the press below it.
- **Use geometry to classify by the published bar plan.** Rejected for the
  platform seam: geometry remains useful to a surface's own hit test, but the
  compositor and AppKit already answer which visible window receives the press;
  duplicating that in ECS would add a second authority and stale-plan race.
- **Special-case only the Column Tabs panel.** Rejected: the top Bar has the same
  ownership fact, and two hit-test policies would drift.
