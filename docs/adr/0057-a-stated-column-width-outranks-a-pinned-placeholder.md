# 0057. A stated column width outranks a pinned placeholder

- Status: Accepted
- Date: 2026-10-28
- Amends [0032](0032-unknown-and-undeclared-native-size-evidence.md)'s pinning
  rule with one exception, and keeps its evidence vocabulary unchanged.

## Context

A window whose `WindowServer` record is all-zero declares no constraint package.
[0032](0032-unknown-and-undeclared-native-size-evidence.md) answers that with a
pin: the column's slot is fixed to the width the window already presents, so the
projection reproduces the window instead of inventing a bound.

The pin was expressed as an ordinary `WidthConstraint::Interval { min: p, max: p }`.
`project_column_width` clamps every request into `[lower, upper]`, so the pin did
not merely shape the projection — it **overrode the column's own width
statement**. `column_width`'s resize path compares the projection of the proposed
intent with the current effective width and returns `Ok(())` without writing
anything when they match, so an explicit `alt+minus` / `alt+equal` on such a
column was accepted as "nothing to do": no state change, no geometry write, no
reported reason.

That is the reported symptom: a window that just opened cannot be widened or
narrowed at all, for as long as it keeps focus, and starts working after focus
leaves it and comes back. The live state behind the report showed it directly —
window 40578 (CC Switch), focused, available, no blockers, column width intent
`Absolute(908)`, and a pinned height constraint `min = max = 1041`: the pin was
still in force, and 908 is exactly the width the window presented. Leaving and
returning wrote a frame, and [0032](0032-unknown-and-undeclared-native-size-evidence.md)
already records that a window only gets a constraint package once something
resizes it, so the pin was replaced by a real interval and the next edit worked.

## Decision

**A pinned width is a placeholder, not a bound.** It is its own
`WidthConstraint::Pinned(points)`, and the projection treats it two ways:

- When the column states no width of its own (`WidthIntent::InheritConfig`, so
  the projection falls back to the inherited configuration), the pin applies
  exactly as before: the slot reproduces the window's own size.
- When the column states a width for itself, the pin is skipped. The statement
  wins, and the window is resized to it. This includes an `Absolute` width Spool
  adopted from the display, because that value is a concrete width, not a
  configuration default.

A declared `Interval` from a real native record keeps the last word in both
cases: it is a bound the window actually reported, and nothing here loosens it.

## Consequences

- `alt+minus` / `alt+equal` (and every other width command) reach a window that
  declares no package on the **first** press. The resize that follows gives the
  application a constraint package, so the next refresh replaces the placeholder
  with the interval the window now declares. The pin is self-clearing.
- A column whose width comes only from configuration (`window_width_presets`, a
  rule's `width`) still waits for the real record before it resizes the window.
  That is the case [0032](0032-unknown-and-undeclared-native-size-evidence.md)
  exists for, and it is unchanged.
- The pin is no longer byte-identical to an interval, so a reader that only wants
  the allowed range has to handle both variants. `WidthConstraint` stays one
  enum precisely so the projection can tell them apart.
- Nothing here changes when a window is admitted, how a first column is created,
  or what `Undeclared` means as evidence.

## Alternatives considered

- **Report a rejection instead of silently doing nothing.** Rejected as the whole
  fix: the user's request is legal, the column has a width it can be told, and
  refusing it would keep the window unusable until an unrelated resize happens.
  A visible refusal would have been better than silence, but it is not the
  answer.
- **Treat the pin as an unbounded interval.** Rejected:
  [0032](0032-unknown-and-undeclared-native-size-evidence.md) is explicit that an
  undeclared record must not be read as "no upper bound", because the projection
  would then choose a width from an absence.
- **Resize the window when its record is undeclared, without a user statement.**
  Rejected: it moves windows nobody asked to move, on evidence that states
  nothing. Only a statement about the column can authorize the resize.
- **Let the alignment path rewrite the pinned column as an explicit intent and
  stop pinning there.** Rejected: alignment already writes `Absolute(observed)`,
  which is why the bug looked like a configured width. Making alignment the
  trigger would tie a projection rule to a different subsystem's schedule.
