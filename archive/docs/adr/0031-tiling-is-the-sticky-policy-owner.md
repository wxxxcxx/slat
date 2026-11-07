# 0031. One `Tiling` record owns sticky tiling policy

- Status: Accepted
- Date: 2026-10-27
- Implements C3-B of [the architecture refactor review](../reviews/architecture-refactor-review-2026-10-26.md).
  Preserves the sticky lifecycle of [0024](0024-tiling-eligibility-floating-and-deck-commands.md)
  and the native-evidence rules of [0023](0023-axis-fit-and-stack-deck-presentation.md)
  exactly; it changes how the state is *held*, not what it decides.

Amended: [0046](0046-horizontal-overflow-does-not-float.md) narrows the
oversized fact to `TooLargeAxis::Height`; width overflow no longer floats.
[0041](0041-placement-is-one-fact-and-one-writer.md) closes §3 and §4.
`Floating` now has one writer (`placement::apply_placement`) for every entry point,
and `write_decision` delegates its placement half to that writer; the demotion no
longer removes the strip members itself. The record, its decisions, and the
`Tiling` present ⇒ `Floating` present rule are unchanged.

## Context

`src/tiling_core.rs` already had the one lifecycle state machine,
`TilingState { NewWindow, PendingSize, Tiled, FloatingTooLarge(axis),
FloatingConstraintConflict, FloatingFitRecovered(reason) }`. The ECS side carried
that same fact in three shapes at once:

- `TilingIneligibleFloat { strip, item, reason, axes, diagnostic }` — a marker
  that stored the reason, the oversized axis *and* the diagnostic phase as three
  separate fields beside the state they described.
- `Floating` — the placement fact, written by the demotion path and by every
  ordinary floating entry point.
- `tiling_eligible: !has_sticky_demotion` — a per-frame boolean in the render
  snapshot.

Two of those were converted into each other:

```rust
fn marker_for_state(strip, item, state) -> Option<TilingIneligibleFloat>;
fn state_for_marker(marker: TilingIneligibleFloat) -> TilingState;
```

A conversion that runs in both directions is the definition of two
representations of one fact, and the round trip was lossy in one direction:
`NewWindow`, `PendingSize` and `Tiled` existed only on the enum side, and the
diagnostic phase existed only on the marker side, so `state_for_marker` had to
rebuild the enum from the marker's `diagnostic` field. The reason and axis were
stored twice (as `reason`/`axes` fields and again inside the state the marker was
built from), and a reader that wanted the state had to reconstruct it rather than
read it.

## Decision

### 1. `Tiling` holds the whole state, once

`src/ecs/tiling_state.rs` defines the component:

| Field | Fact |
| --- | --- |
| `state: TilingState` | the whole sticky lifecycle state, reason and phase included |
| `strip: Entity` | the strip that owned the item when the decision was recorded |
| `item: StackItemId` | the stable item identity, which survives the demotion (ADR 0024) |

Presence of the component means "tabs policy holds a sticky decision for this
item". `Tiling::sticky(strip, item, state)` is the only constructor and it
returns `None` for `NewWindow`, `PendingSize` and `Tiled`: a tiled item has no
sticky record, so the type cannot express one.

The reason, the oversized axis and the diagnostic phase are now *questions asked
of the state*, not stored copies:

- `reason_of(state) -> Option<FloatingReason>`
- `too_large_axis_of(state) -> Option<TooLargeAxis>` (also the one derivation
  the Tabs diagnostic uses for its `too_large_axis` report)
- `diagnostic_of(state) -> Option<TilingDiagnostic>` with
  `TilingDiagnostic { Unfit, FitRecovered }`

`TilingDiagnostic` is a projection of the state, never a field beside it, which
is what removes the need for `state_for_marker`.

### 2. One writer, and it owns the compatibility bit

`tiling_state::write_decision(commands, members, decision)` is the only writer of
sticky policy. It takes the item's member entities and one `TilingDecision`:

| Decision | Writes |
| --- | --- |
| `Demote(tiling)` | clears `RetilePending`, inserts the record, states `Floating` |
| `Diagnose(tiling)` | replaces the record, states `Floating` (placement unchanged) |
| `Retile` | removes the record, `Floating`, and `RetilePending` |
| `Refuse` | clears `RetilePending`, states `Floating`, keeps the record |

The two call sites are `tabs_runtime::demote_ineligible_items` and
`tabs_runtime::update_marked_item_diagnostics`, plus `triggers::prepare_retile`
for the explicit retile. No caller assembles a `Tiling` or pairs it with
`Floating` itself, so the compatibility bit cannot disagree with the record: a
record always comes with the placement.

### 3. `Floating` stays a compatibility bit, not a derived query

This is the deliberate boundary of C3-B. `Floating` remains the placement fact
and about a dozen ordinary entry points (a rule, a capability refusal, a user
choice, a Space move) still write it directly. Those windows hold `Floating` and
*no* `Tiling`, which is exactly how "tabs policy demoted this item" and "this
window floats for another reason" stay distinguishable. Moving every ordinary
floating write behind a derived query is later work; nothing here assumes it has
happened.

### 4. Structural membership keeps its two owners

The demotion path removes the item's members from the strip; the retile path
inserts them. C3-B does not add a third membership writer and does not claim to
have converged these two. Their write is a strip-level operation, not a
per-window component write, which is why it stays outside `write_decision`.

### 5. Readers read the record, not a conversion

`Windows::participation` and the Tabs command read fill `ParticipationFacts` from
`Option<&Tiling>` instead of `Option<&TilingIneligibleFloat>`. `Participation`'s
public predicates are unchanged; `class()` reports the sticky reason and the
derived phase from the same record. `layout::render_snapshot` reads `Has<Tiling>`
and shares `participation::tiling_eligible_of` as before.

The module-level `#![allow(dead_code)]` on `participation.rs` is gone. The items
whose only reader is the participation fixture suite now carry item-level
`#[allow(dead_code, reason = "...")]` naming that test, and the facts that
production does read (`Tiling`'s state, strip and item, `reason_of` and
`diagnostic_of` through the demotion log, `too_large_axis_of` through the Tabs diagnostic)
need no exemption.

## Consequences

- `marker_for_state` and `state_for_marker` are deleted, along with
  `TilingIneligibleFloat` and `TilingIneligibleDiagnostic`. The state is read
  where it is stored instead of being reconstructed from a marker's phase field.
- The reason and axis are no longer stored twice, so a demotion cannot record a
  `TooLarge(axis)` state with a different axis.
- `Tiling` is one component with one writer, so "which code path wrote sticky
  policy" has one answer, and a new sticky decision cannot appear in a third
  place by accident.
- The demotion now logs the recorded reason and phase at `DEBUG`. That is a
  read of the record that production actually performs, not a test-only accessor.
- Cost: an entity with a sticky record carries a 3-field component instead of a
  5-field one, and `Participation` reads the reason and phase through two small
  `match`-based functions instead of two field copies.
- Deliberately **not** done: `Floating` as a derived query surface, the ordinary
  floating write paths, and the two structural membership owners. C3 as a whole
  is not complete after this ADR, and the review's C3 target model should not be
  read as implemented.

## Verification

- `src/ecs/tiling_state.rs`:
  - `a_sticky_record_reports_its_reason_axis_and_phase_from_the_state` — the
    reason, axis and phase are derived from one state.
  - `a_tiled_or_pending_state_has_no_sticky_record` — the component cannot hold a
    state that is not sticky floating.
  - `demotion_writes_the_record_and_the_compatibility_placement_together`,
    `a_diagnosis_updates_the_record_and_leaves_the_placement_floating`,
    `an_accepted_retile_clears_both_the_record_and_the_placement`, and
    `a_refused_retile_keeps_the_record_and_the_floating_placement` — each
    decision's component writes, including the compatibility bit.
- `src/tests/participation.rs`: every retired reader expression is evaluated
  against `Tiling` (not a marker) and compared with the projection on the tiled,
  floating, TooLarge, ConstraintConflict, FitRecovered, pending-unknown, parked,
  minimized, hidden, native-fullscreen, and native-tab group fixtures.
- `src/tests/window_policy.rs`:
  `policy_floating_rejects_retile_without_scheduling_retry` pins that a refusal
  keeps the record, its reason, and the placement bit;
  `an_ordinary_floating_entry_point_records_no_sticky_tiling_state` pins that a
  non-policy float writes no record; and
  `an_accepted_explicit_retile_clears_the_placement_bit_through_the_writer` pins
  the accepted side.
- `src/ecs/tabs_runtime.rs` inline tests keep the demotion, no-demotion, native
  tab group and fit-recovery coverage, now asserting `Tiling.state()` and
  `Floating` through one `assert_record_implies_placement` helper.
- `cargo fmt`, `cargo test -p spool` (1923 passed; 0 failed; 2 ignored),
  `cargo test --workspace`, `cargo clippy -p spool --all-targets -- -D warnings`,
  `cargo clippy --workspace --all-targets -- -D warnings`, and `git diff --check`
  are clean.

## Considered options

- **Keep the marker and add `Tiling` beside it.** Rejected: that is the two
  representations this ADR removes, and every reader would have had to pick one.
- **Store `reason`/`axes`/`diagnostic` as fields of `Tiling` next to the state.**
  Rejected: the reason and axis already exist inside `FloatingTooLarge(axis)` and
  `FloatingFitRecovered(reason)`, and a second field is how the marker drifted
  from the enum. The phase is derived instead.
- **Make `Floating` a derived query written only by the writer.** Rejected for
  this stage: about a dozen ordinary floating entry points would have had to move
  in the same change, which mixes a state-ownership refactor with a placement
  write-path convergence and makes neither reviewable.
- **Fold the structural membership writers into `write_decision`.** Rejected:
  membership is a strip-level edit with its own reflow and revision rules, and
  the writer would then need `&mut LayoutStrip` from three different query types.
