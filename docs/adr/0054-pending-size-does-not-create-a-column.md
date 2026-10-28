# 0054. Pending native size evidence does not create a navigable column

- Status: Accepted
- Date: 2026-10-28

## Context

A newly discovered window was admitted to its Space's `LayoutStrip` whenever
window policy answered `Tile`. That decision answers whether the window belongs
in the tiled view from its capabilities and placement preference; it does not
answer whether a trustworthy native size projection exists yet. The two
questions were accidentally coupled.

A concrete Finder window exposed the defect. Its native size constraint record
was repeatedly `Unusable`, so `NativeWindowSizeRange::Unknown` correctly made its
width projection `UnsupportedConstraint`. The structural placement had already
run, however: the window occupied a single-window column. Column Tabs diagnosis
then classified the item as `PendingSize`, but only sticky floating states are
demoted there, so the empty-looking column remained. Directional navigation
walked from the previous usable column to this blocked column instead of the
next usable window.

## Decision

A stable native size answer is required for a window's **first** structural
entry into a strip:

- `Known`, `KnownUnbounded`, and `Undeclared` are stable answers.
- `Unknown`, including missing, malformed, failed, and `Unusable` reads, is not a
  size answer and cannot create a first column.
- A pending first arrival retains identity, native frame, rules, visibility, and
  floating policy, but lands outside every strip through the existing
  `PlacementDecision::Deferred` and `RetilePending` mechanism.
- A committed stable answer retries through the ordinary retile entry, so the
  first successful admission has one structural path and no duplicate column.
- The gate is first-entry only. A window already confirmed and holding a column
  keeps that column and its last confirmed state if a later read becomes
  `Unknown`.

`Windows::navigable_strip` remains a defensive projection. It removes a member
whose first defaults transaction still lacks stable evidence, even if a race or
legacy state left it in the strip. Removing a member through `LayoutStrip`
removes an emptied column, so navigation indices stay compact and direction
resolution cannot target the blocked pseudo-column.

## Consequences

- A window whose platform surface cannot publish usable constraints remains
  outside layout and navigable columns indefinitely, without frame-by-frame
  rebuilding. The native-size ledger continues to document the gap.
- `Undeclared` still admits a column and pins it to the window's current frame;
  it is an answer, not an unknown read (ADR 0032).
- Existing stacks, Column Tabs, sticky floating policy, and confirmed-window
  unknown behavior are unchanged.
- Directional navigation sees a compact retained layout, not raw membership, so
  removing a blocked item cannot leave a positional hole or shift `alt+h/l`
  across an empty column.

## Alternatives considered

- **Treat `PendingSize` as sticky floating.** Rejected: pending is not a policy
  refusal, and a sticky record would require an explicit retile after evidence
  eventually arrives.
- **Keep the column and filter it only from navigation.** Rejected as the only
  fix: it leaves layout geometry, Column Tabs, and inspection describing a
  window as a tile even though no usable width exists. Navigation projection is
  retained as a second safety boundary, not as the structural contract.
- **Special-case Finder or its bundle identifier.** Rejected: unknown native
  evidence is a general platform condition, and the capability/policy path must
  stay application-neutral.
