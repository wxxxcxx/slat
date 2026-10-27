# 0034. Click intent owns reveal, and a sheet is a reveal proxy for its window

- Status: Accepted
- Date: 2026-10-27
- Narrows the "a marked window that is not the focus is not exposed" rule in
  [ARCHITECTURE.md](../ARCHITECTURE.md) for exactly one input — the click — and
  adds one read-only attribution path. It changes nothing about
  [0006](0006-declarative-state-driven-window-management.md),
  [0017](0017-the-strip-is-a-scrollable-surface.md), or the admission rules in
  [WINDOW_POLICY.md](../WINDOW_POLICY.md). The declared non-goals around sheets
  and modal focus stay as they are: no sheet entity, no sheet column, no focus
  proxy, no parent/child window model.

## Context

Every way Spool brings a window into view hung off a **confirmed** focus. The
click path requested focus and stopped there; `AutocenterWindow` and
`ensure_focused_column_visible` ran on `Added<FocusedMarker>`; `reveal_focused_window`
(the `alt+r` command and `spool window reveal`) reads `Windows::focused()` and
returns `no_focused_window` without it; `reshuffle_layout_strip` returns
immediately for any entity that is not the confirmed focus. The design was
deliberate and documented: a column outside the viewport is drawn as a sliver, so
"not fully visible" was not considered a state worth correcting, and the
confirmed focus was the only thing allowed to overrule the position mode.

That holds as long as focus can be confirmed. macOS confirms focus by answering
`AXFocusedWindow` with the window's number. While a **sheet** is open — a Chrome
save panel, a document's save prompt, a permission prompt — the application
answers with the sheet, and the sheet's accessibility element has no window
number at all. So:

- the explicit focus request for the window under the sheet submitted fine and
  then never confirmed: `source=explicit, submission_failed=false,
  outcome=exhausted, readbacks=3` in `spool session inspect`;
- observing "the focused window is not one I track" sets `ObservedFocus::Untracked`,
  which makes `confirmed_entity()` `None`, so `FocusedMarker` is removed from
  every window rather than kept on a stale one;
- with no confirmed focus nothing scrolled, nothing revealed, and the click that
  was supposed to bring the column back did nothing visible. The user was left
  with a sliver they could click as many times as they liked.

Two separate facts are missing, and they need separate answers.

1. A click on a tracked window is unambiguous intent about **that column**. It
   does not need a confirmation of anything: the user's pointer already named the
   target.
2. A click on a sheet is intent about the window the sheet belongs to. The sheet
   is not a window Spool manages, and the platform's own account of the surface
   (`AXSheet` role, no window number, an association list naming its owner) is the
   only evidence available for who that is.

## Decision

### Click intent owns reveal

When the mouse-down hit test resolves to a tracked tiled window, the input path
inserts `EnsureVisibleMarker` for that entity in addition to the focus request it
already made. `ensure_visible_in_strip` then closes exactly the shortfall between
the column's slot and the viewport, and does nothing when the column is already
fully visible.

- Reveal is **not** gated on `FocusedMarker`, on a pending request, or on the
  application being frontmost.
- The focus request is unchanged: one request, the same one the click made
  before. Reveal is not a second activation and never writes focus.
- The sliding rule stands: reveal moves the strip by the shortfall only, never to
  the position mode's anchor, so `center`/`left`/`right` keep owning the anchor
  they were given. A fully visible column moves nothing.
- `reshuffle_layout_strip` keeps its "not the focus, not exposed" rule. The click
  is the only input that says "this column, now"; a stray `ReshuffleAroundMarker`
  still does not.

### A sheet is a reveal proxy, never a layout item

A click that resolves to a native surface with no tracked entity is still reveal
intent, for the window that owns the surface. The attribution accepts one
evidence chain and refuses everything else:

1. The surface must have an owning process in the `WindowServer` inventory.
   Unreadable inventory is `OwnerUnknown` — no action.
2. A tracked window must list the surface in its `SLSCopyAssociatedWindows`
   (associated-window) result. No such window is `NotAssociated`; only windows of
   another process are `OtherProcess`.
3. That window must be **the same process** as the surface, **tiled**, and
   **available** (`NotTiled` otherwise).
4. That window must be a member of the **active** Space's strip (`OtherSpace`
   otherwise). A hidden Space never moves for a click on the visible one.
5. Exactly one window must survive all four. Two survivors are `Ambiguous`.

On success the parent gets `EnsureVisibleMarker` and nothing else: no focus
request, no confirmation, no `FocusedMarker`. The surface itself is recorded as
`FocusSignal::Untracked`, exactly as before, because that is the truth about the
window the application says is focused.

Geometry, title similarity and "the frontmost application is probably the one"
are explicitly not evidence. A wrong guess scrolls a column the user did not
click, which is worse than doing nothing.

When no single parent is evidenced, nothing moves and one bounded diagnostic is
recorded per surface (at most eight surfaces per session). Doing nothing silently
forever would have left the next report as undecidable as this one.

## Consequences

- A click on a partially visible tiled window now moves the strip, even though
  focus may never confirm. This is a visible behaviour change and the whole point
  of the ADR. It is bounded by the shortfall rule: a fully visible window still
  moves nothing.
- A click on a sheet reveals its window when the platform's association list names
  it. The association list is a private API (`SLSCopyAssociatedWindows`) that
  Spool already trusts in two other places — the focus-follows-mouse child-window
  probe and the Space-handover membership widening. Its behaviour for sheets was
  **not** measured on a live system in this change; the failure mode if it does
  not name sheets is the old behaviour (nothing moves, one diagnostic), not a
  wrong window.
- A sheet still creates no entity, enters no strip, and holds no column. An
  application that reports a sheet as `AXWindow` + `AXDialog` is still refused by
  admission, because it has no window chrome. Nothing in the admission rules
  changed.
- Focus confirmation semantics are untouched. A sheet still makes
  `confirmed_entity()` `None`; Spool still does not translate "sheet has focus"
  into "the parent is focused". That translation is the natural next step, and it
  is a global contract change that needs its own ADR — this one deliberately does
  not take it.
- `ax_window_id` failing on the focused element (`Error::InvalidInput`) now
  counts as "the focused window could not be read" in the state-sync audit, the
  same as `kAXErrorNoValue`, and asks for one revalidation. The focus-query WARN
  carries the pid and the application name, so the next report of this shape is
  attributable from the log alone.
- Rolling back is per-hunk: the reveal insertion in the mouse path, the
  association attribution, and the two diagnostics are independent.

## Alternatives considered

- **Translate a sheet's focus into its parent's focus** (make
  `AXFocusedWindow` follow `AXParent` to a tracked window). This is the
  semantically complete fix — it would repair `FocusedMarker`, passthrough and
  directional navigation at once — but it changes the confirmation contract for
  every application's sheets and dialogs, and it contradicts the declared
  non-goal about sheet/modal focus proxies. It also has to answer questions this
  ADR does not: what happens when the sheet closes after its parent dies, and
  whether a standalone `AXDialog` may ever be focused on its own. Deferred, not
  rejected.
- **Reveal on every `ReshuffleAroundMarker` for any entity.** This would have
  fixed the symptom without any click semantics, and would also move the strip
  for every duplicate focus notification macOS sends.
- **Geometric containment or title matching for the sheet.** Rejected: the sheet
  and its parent overlap, any heuristic over frames or titles can cross windows
  and displays, and the failure is a strip that scrolls the wrong column while the
  user is looking at a save dialog.
- **Do nothing and document the gap.** Rejected: the click is the user's
  strongest statement of intent in the product, and it was being discarded one
  line after it arrived.
