# 0042. One landing applies a layout decision at both stages

- Status: Accepted
- Date: 2026-10-28
- Implements A13 of
  [rule-redundancy-audit-2026-10-27](../reviews/rule-redundancy-audit-2026-10-27.md),
  and narrows the scope note in
  [0041](0041-placement-is-one-fact-and-one-writer.md) ("does not touch A13's
  two-stage `layout_decision` application"). It keeps every rule
  [0024](0024-tiling-eligibility-floating-and-deck-commands.md),
  [0031](0031-tiling-is-the-sticky-policy-owner.md) and
  [0033](0033-focused-column-insertion.md) established: tabs policy still owns a
  demoted item's placement, the sticky record stays outside `LayoutDecision`, and
  a new window still enters after the column that had focus. It does not touch
  A14's structural-membership command surface and does not change any reveal,
  focus, Tabs, or height rule.

## Context

`window_policy::layout_decision` answers *how* a managed window belongs: `Tile`,
`Float(reason)`, or `Defer`. Two transactions applied that answer, and each had
its own copy of what each decision meant:

| Stage | Location before this ADR | `Defer` | `Float(reason)` | `Tile` |
| --- | --- | --- | --- | --- |
| defaults | `ecs/triggers.rs::apply_window_defaults` | place `Floating` | place `Floating` unless the reason is `Rule` | write the tiled frame, mark the defaults applied |
| positions | `ecs/triggers.rs::apply_window_positions` | place `Floating`, drop the applied half | place `Floating`, finish the defaults latch | enter the strip, clear the placement, finish the defaults latch |

The two copies had already drifted in the way the audit predicted: only the
positions stage removed the membership on a float, only the defaults stage kept
a rule float transactional, and only the positions stage retired the defaults
latch. Any new side effect of a decision had to be remembered in two places, and
the second place was always the one that got forgotten.

ADR 0041 made the placement fact one writer (`placement::apply_placement`); the
question of *which* placement a decision means was still answered twice.

## Decision

### 1. One entry applies a decision

`placement::apply_layout_decision(commands, members, decision, stage)` is the
only production code that reads a `LayoutDecision` in order to write its
consequences. It returns a `LandingOutcome` (`Deferred` / `Floating` /
`Member`), which is the whole of what a caller still needs to know about its own
remaining work.

The three decisions are read once, not once per stage:

| `LayoutDecision` | Placement stated | Outcome |
| --- | --- | --- |
| `Defer` | `PlacementDecision::Float` | `Deferred` |
| `Float(reason)` | `PlacementDecision::Float`, unless this stage keeps a rule float transactional | `Floating` |
| `Tile` | `PlacementDecision::Tile` where the stage may state a membership, `Float` when tabs policy owns the item, none in the defaults stage | `Member`, or `Floating` for a policy-held item |

Placement still goes through `apply_placement`, so this ADR adds no writer of
`Floating`: the entry states the decision, the placement writer states the fact
and the strip departure, and the `RetilePending` latch follows as ADR 0041
established.

### 2. The stage names what this moment allows, not what the decision means

`LandingStage` is an explicit small value, and each variant carries the one fact
that differs:

| Stage | Carried fact | `Defer` | `Float(Rule)` | `Float(other)` | `Tile` |
| --- | --- | --- | --- | --- | --- |
| `Defaults { frame_settled }` | whether the transaction's own frame work finished | place `Float`; leave pending | state nothing: the rule's frame work still owns the window | place `Float` | state no membership; mark the applied latch only when the frame settled |
| `Positions { policy_owns_placement }` | whether tabs policy holds the item outside the layout | place `Float`; drop the applied half so the retry runs again | place `Float`; finish the latch | place `Float`; finish the latch | the caller enters the strip, then the entry places `Tile` and finishes the latch |

Three rules live only in the stage, and they are exactly the differences the two
copies used to encode silently:

- **The defaults stage may not state a membership.** Entering a strip is the
  positions stage's structural edit, and stating `Tile` from the defaults stage
  would also retire a `RetilePending` latch that a later attempt owns.
- **A rule float stays transactional.** The rule's frame is the defaults
  transaction's own work, so its placement waits for that work, exactly as
  before.
- **A demotion is not re-entered.** `policy_owns_placement` is a stage input, not
  a `LayoutDecision` variant: the rules question "how does this window belong"
  stays free of tabs policy (ADR 0024, ADR 0031).

### 3. The defaults latch is part of the landing

`WindowDefaultsApplied` and `finish_pending_window_defaults` moved into the same
entry, because "the decision landed" is the only condition that ever justified
writing them. A deferred landing writes neither: the defaults stage leaves the
window pending, and the positions stage drops only the applied half so the retry
runs the complete defaults transaction again.

The placement is stated **before** the latch, in both stages. That order is
load-bearing: `window_floating_trigger` reads `WindowDefaultsPending` to decide
whether an arrival already owns its frame, so a window whose defaults are being
finished must still read as pending when the marker appears.

### 4. The structural entry keeps its owner, and says so by name

`lands_in_layout(decision, stage)` answers the one question the positions caller
must ask before the landing: will this landing state a member placement? Only
then does the caller perform `layout::enter_layout` (ADR 0033), and only after
that does the entry state `PlacementDecision::Tile`. A window whose strip cannot
be resolved — no unique native Space yet — returns before the landing, so it
stays stated as floating and pending, exactly as before.

## Consequences

- One implementation of "what `Tile` / `Float` / `Defer` mean", for both stages.
  A new side effect of a decision is one edit.
- The defaults stage and the positions stage now differ only in what they may
  write: no membership from the defaults stage, no final latch from either
  before its placement.
- The branch count moved rather than disappeared, and that is the point: the
  decisions are read once, and each stage's table row is the list of effects that
  moment allows.
- Behaviour is unchanged for: rule float, capability float, chrome-less and
  non-standard defaults, a deferred arrival waiting for capabilities or for a
  unique native Space, retile and new-window insertion anchors, Space
  reassignment and minimize/fullscreen order, focus/reveal, Tabs, and height
  membership.
- Not done here: A14's single structural-membership command surface. The
  remaining structural writers are unchanged, and the placement writer still
  performs the departure half.
- One other writer of the applied latch remains, and it is not a landing: the
  `DefaultWindowFrame` native-commit readback in `ecs/systems.rs` marks the
  defaults applied when the frame it asked for is confirmed. That is a
  confirmation about geometry, not a second reading of the decision.

## Verification

- `src/ecs/placement.rs` unit tests: each stage's landing for `Tile`, `Float`
  (rule and capability), and `Defer`; the applied latch only when the frame
  settled; the defaults stage stating no membership and keeping a queued retile;
  a policy-held item not re-entered; the same decision applied twice changing
  nothing; the floating-and-member combination never formed; and the
  `lands_in_layout` predicate agreeing with the landing's outcome.
- `src/tests/placement.rs`: the deferred arrival stays pending through both
  stages and finishes when the capability read settles, the rule and capability
  float fixtures assert the finished latch, and
  `one_landing_applies_a_layout_decision` scans the two stage functions for
  exactly one landing call and no direct `apply_placement`.
- `cargo test -p spool`: 2045 passed, 0 failed, 2 ignored. `cargo clippy -p
  spool --all-targets` is clean.
