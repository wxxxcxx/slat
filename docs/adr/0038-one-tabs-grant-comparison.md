# 0038. One comparison says whether a Tabs raise grant is still current

- Status: Accepted
- Date: 2026-10-28
- Implements A2 (P0) in
  [rule-redundancy-audit-2026-10-27](../reviews/rule-redundancy-audit-2026-10-27.md).
  It preserves the outcome rules of
  [0026](0026-column-tabs-vs-native-tabs.md),
  [0027](0027-logical-window-items.md),
  [0029](0029-tabs-command-context.md) and
  [0030](0030-intent-ticket.md) exactly: it changes how the question is
  *expressed*, not what it decides.

## Context

A Column Tabs raise is authorized by one `TabsRaisePermit` issued from one
queued `TabsFocusRequest`. Before this record, six decision points each asked
"is this grant still current?" by comparing their own subset of the same facts,
and two more compared only the ownership identity:

| Decision point | Facts it compared | Consequence on stale |
| --- | --- | --- |
| `focus.rs::focus_window_trigger` (admission) | ownership marker (identity **and** written generation), incarnation, selection revision, presentation generation, permit phase `Issued` | silent return; the token is not replaced |
| `focus.rs::prepare_tabs_submission` (before the native write) | the same four, plus permit phase `Registered` | `tabs_raise.clear()`, `block("tabs_raise_stale")` |
| `tabs_runtime.rs::maintain_tabs_owned` (ownership write) | identity triple **and** written generation of the marker it is about to write | write the marker |
| `tabs_runtime.rs::maintain_tabs_owned` (grant invalidation) | the frame's *projected* identity, presentation generation, selection revision | `raise.clear()` |
| `tabs_runtime.rs::request_tabs_focus` | runtime mode, selection revision, presentation generation, ownership marker, incarnation | `raise.clear()` |
| `tabs_runtime.rs::maintain_tabs_raise_permit` | selection revision, presentation generation, ownership marker, incarnation | `raise.clear()` |
| `tabs_runtime.rs::queue_raise` (found while implementing) | identity triple only | `raise.clear()` |
| `tabs_runtime.rs::request_tabs_focus` (marker adoption) | identity triple only | keep the queued request's older generation |

Two things made the subsets differ, and both are real:

1. **Two evidence levels.** The ownership projection pass
   (`maintain_tabs_owned`) runs *before* this frame's `TabsOwned` markers and
   native incarnations are written, so it can only judge the projection it just
   computed. Every other decision point re-reads markers and the native window.
2. **The permit's own phase.** `Issued` admits one effect, `Registered` spends
   one native submission, and a replay must authorize nothing.

Everything else was drift waiting to happen. Adding one dimension — a viewport,
a participant cohort — meant finding all six sites, and a dimension added to one
site answered a question the other five did not. The research risk this record
removes is the one [0030](0030-intent-ticket.md) removed for frame writes: the
comparisons are all `u64` pairs, so pairing the selection revision with the
presentation generation in the wrong order compiles silently.

## Decision

### 1. The ownership identity and the marker are two named facts

`src/ecs/tabs_runtime.rs` defines `TabsOwnership` (the `(strip, column, item)`
identity) and keeps `TabsOwned` as that identity plus the presentation
generation the projection held when the marker was written. `TabsOwned`'s fields
are private; all three questions about a marker are named methods:

- `ownership()` — which item this marker states, without its generation;
- `presentation_generation()` — the generation it was written under;
- `is_projection_of(ownership, generation)` — whether the ownership projection
  has anything to write this frame.

`tabs_item_representative` now returns `TabsOwnership` instead of a bare
triple, so the two identity-only comparisons (`queue_raise`'s pre-check and
`request_tabs_focus`'s marker adoption) name the type they compare.

### 2. `TabsAuthFacts` is the observation, `TabsAuthEvidence` names its level

```rust
pub(crate) struct TabsAuthFacts {
    evidence: TabsAuthEvidence,        // Markers { owned, incarnation } | Projection { owned }
    selection_revision: u64,
    presentation_generation: u64,
}

TabsAuthFacts::from_markers(owned, incarnation, &selection, &presentation)
TabsAuthFacts::from_projection(owned, &selection, &presentation)
```

The two counters are read from `TabsSelectionState` and
`TabsPresentationState` by the constructors, not passed as two adjacent `u64`s,
so a caller cannot transpose them and cannot state a counter it did not read.
`TabsAuthEvidence` has exactly two variants because exactly two levels exist; a
third level is added here, once. `None` is a fact the state does not currently
state — no marker, unknown window, nothing projected — and it makes a grant
stale rather than silently satisfied.

### 3. One implementation, and stale reasons are named

```rust
pub(crate) trait TabsGrant: Copy {
    // owned(), incarnation(), selection_revision()
    fn is_current(&self, facts: &TabsAuthFacts) -> Result<(), TabsStale>;
}
```

`TabsRaisePermit` and `TabsFocusRequest` both implement `TabsGrant`, and
`is_current` has one default body. It returns the first failing dimension in a
documented, tested order:

1. `OwnershipReleased` — nothing owns the target now, or its ownership is not
   observable;
2. `OwnershipMoved { granted, current }` — a different `(strip, column, item)`;
3. `OwnershipRewritten` — the marker carries a different generation than the
   grant (marker evidence only);
4. `IncarnationChanged` — a different native window, or unknown (marker
   evidence only);
5. `PresentationAdvanced` — the presentation projection moved past the grant;
6. `SelectionAdvanced` — the remembered selection moved past the grant.

`GrantReleased` and `GrantAdvanced` complete the enum: they are the grant's own
phase, asked by the same entry.

### 4. The phase is part of the grant's currency

`TabsRaiseState::register` and `consume_for_submission` take the facts, run the
one comparison, then advance the phase:

```rust
state.register(permit, &facts)?;        // Issued -> Registered
state.consume_for_submission(permit, &facts)?; // Registered -> Submitted
```

`TabsRaiseState::can_submit` is retired; a caller can no longer ask about the
phase and then forget to spend it, and a stale look-up leaves the grant in its
issued phase exactly as before.

### 5. Call sites choose only the consequence

| Call site | Consequence |
| --- | --- |
| `focus_window_trigger` | silent return; no replacement request, passive record untouched |
| `prepare_tabs_submission` | `tabs_raise.clear()` + `focus.requested.block("tabs_raise_stale")` |
| `maintain_tabs_owned` (projection) | `raise.clear()` |
| `request_tabs_focus` | `raise.clear()` |
| `maintain_tabs_raise_permit` | `raise.clear()` |
| `maintain_tabs_owned` (marker write) | write the marker, or remove it |

Two conditions stay outside the predicate because they are not grant facts:

- **Session gating.** `mode == Enabled` in `request_tabs_focus` and
  `effects_allowed` (mode, Mission Control, initializing) in
  `maintain_tabs_owned` are the session's answer to "may Tabs act now", which
  [0029](0029-tabs-command-context.md) already owns. They remain named
  conditions beside the grant check.
- **Order repair.** `order_repair_attempted` is about one native repair of a
  grant that is otherwise current.

### 6. Privacy is the enforcement

`TabsRaisePermit` and `TabsFocusRequest` keep their fields private to
`tabs_runtime`, and `TabsFocusRequest` gained `new`. A second hand-written
comparison in `focus.rs` therefore cannot compile, and
`the_grant_comparison_lives_in_one_implementation` fails if one is copied back
inside the module.

## Consequences

- Eight hand-written field subsets become zero: five decision points ask
  `TabsGrant::is_current`, one asks `TabsOwned::is_projection_of`, and two name
  `TabsOwnership` directly.
- A new invalidation dimension is one edit. It gets a `TabsStale` name, so the
  reason is inspectable instead of being a `||` chain.
- Behaviour is unchanged, including the two asymmetries that exist for real
  reasons: the projection pass still judges no marker generation and no
  incarnation, and effects gating is still per-caller.
- Cost: one `Copy` facts value per decision. The counters are read once, so a
  decision cannot observe a pair from two different moments.
- Not merged, deliberately: the C6 Tabs epoch (three counters into one), the
  `TabsSelectionState` map, the raise record's `order_repair_attempted`, and
  `diagnose_column`'s diagnostic question ("does this marker name this strip and
  this item?", which ignores the column on purpose).

## Verification

- `src/ecs/tabs_runtime.rs` (predicate level, no World):
  - `a_grant_is_current_only_while_every_observed_dimension_holds` — the valid
    path plus each of ownership released/moved, marker generation, incarnation
    (changed and unknown), presentation generation and selection revision.
  - `the_projection_judges_only_the_dimensions_it_can_observe` — the projection
    evidence level answers the same shared dimensions and skips the
    marker-only ones.
  - `the_first_failing_dimension_decides_the_reported_reason` — the documented
    priority, with several dimensions failing at once.
  - `a_queued_request_and_an_issued_permit_are_judged_the_same` — both grant
    shapes answer identically over ten fact sets.
  - `the_raise_state_advances_only_the_grant_it_still_holds` — a stale look-up
    does not spend the grant, a replay is `GrantAdvanced`, a cleared state is
    `GrantReleased`.
  - `a_marker_states_a_projection_only_at_the_same_identity_and_generation` —
    the ownership-write question.
- `src/tests/command_dispatch.rs` (decision-point consequences):
  - `tabs_submit_revalidation_rejects_stale_ownership_generation_incarnation_and_selection`
    gains the marker-generation dimension: five mutations, one set of
    submit-time assertions (no `focus_with_raise`, no raise, permit cleared,
    not confirmed, blocker `tabs_raise_stale`).
  - `the_ownership_projection_clears_a_grant_it_no_longer_publishes` — the
    projection evidence level clears a grant whose presentation generation was
    superseded.
  - `the_grant_comparison_lives_in_one_implementation` — source assertion:
    `focus.rs` names no grant field, and `tabs_runtime.rs` implements
    `is_current` exactly once.
  - The existing pins are unchanged and pass: `tabs_grant_stales_on_selection_or_ownership_change`,
    `submitted_tabs_permit_cannot_authorize_a_second_focus_or_raise`,
    `stale_generation_before_native_submission_is_refused`,
    `queued_tabs_focus_revalidates_stale_permit_at_submit`,
    `tabs_focus_exhaustion_clears_raise_permit`,
    `selection_revision_refreshes_every_tabs_member_generation`,
    `direct_tabs_raise_requires_the_exact_tabs_grant`.
- `cargo fmt`, `cargo test -p spool` (2000 passed; 0 failed; 2 ignored),
  `cargo test --workspace`, `cargo clippy -p spool --all-targets -- -D warnings`,
  `cargo clippy --workspace --all-targets -- -D warnings`, and
  `git diff --check` are clean.

## Considered options

- **One wide predicate used by every site.** Rejected: the projection pass runs
  before this frame's markers and native reads are written, so forcing the
  marker checks onto it would clear grants earlier than today. The strictness
  difference is now a named evidence level instead of six silent subsets.
- **A boolean helper per call site** (`permit_matches_owned`,
  `permit_matches_selection`, …). Rejected: that is the same six field lists,
  only shorter, and the reason for a refusal stays unnamed.
- **Fold the session gate into the facts.** Rejected: "may Tabs act now" is a
  different question with a different owner (ADR 0029), and folding it in would
  make a mode change look like a stale grant.
- **Do the C6 epoch in the same change.** Rejected: this record must hold with
  the three counters as they are; an epoch refactor is a separate decision.
