# Native tab raw-intake tests (2026-09-20)

Scope: mock-world tests for the *raw* `SpaceHandoverHalf` /
`SpaceTransitionObserved` intake in `src/ecs/handover.rs`. Test-only work.

## Files

| File | Change |
|---|---|
| `src/tests/space_handover_intake.rs` | new; 25 tests |
| `src/tests.rs` | one registration line: `mod space_handover_intake;` |

## Method

* `TestHarness` + `MockState` only — the fixtures `independent_windows.rs` and
  `space_pairing.rs` use. A successor is staged the way a native surface
  appears (`SpawnWindowTrigger::new` on an untracked id), and its frame is read
  from `mock_state.actual_window_frame(0)`, so no helper needs `IRect`.
* Halves are written directly as `Event::SpaceHandoverHalf` with the `at`
  instant supplied by the test. Callback instants come from
  `Instant::now().checked_sub(..)` via a local `ago(ms)` helper — no test
  sleeps and none depends on real elapsed wall time.
* `TimeUpdateStrategy::ManualDuration(16ms)` is installed where a frame bound
  matters.
* Assertions are observable only: which `Entity` a native id answers with
  (`find_window_entity`), the tracked `Window` id set, and columns in the Space
  under test. No assertion names a private type.

### Fidelity note

The departing surface must be withdrawn (`published = false`, `ordered_out =
true`) when a test models a real substitution. Otherwise the mock keeps
offering the departed native id and reconciliation re-admits it as an ordinary
window, which is not what the substitution leaves behind. `withdrawn()` mirrors
the same helper in `space_pairing.rs`.

## Results

```
cargo test -p spool -- space_handover_intake::
test result: ok. 25 passed; 0 failed; 0 ignored; 0 measured; 1249 filtered out
```

Raw exit status: 0. `cargo clippy -p spool --tests`: no warnings for this file.
`cargo fmt` clean.

### Covered

| Case | Test |
|---|---|
| Real burst: join1, untracked leave999, tracked leave0 | `a_pair_ignores_an_untracked_leave_between_join_and_source_leave` |
| Leave delivered before its partner | `a_tracked_leave_delivered_before_the_join_still_pairs` |
| Split popup: popup join + tracked leave frame 1, real join frame 2 | `a_split_popup_join_does_not_consume_the_leave_the_real_successor_needs` |
| Unknown auxiliary join does not steal the edge | `an_unknown_auxiliary_join_does_not_steal_the_successor_edge` |
| Delayed callback: leave at `now-100ms` frame 1, join at `left+1ms` frame 2 | `delayed_callback_halves_still_pair_across_a_frame_boundary` |
| Duplicate leave does not renew the pairing window | `a_duplicate_leave_does_not_renew_the_pairing_window` |
| Halves >50 ms apart never pair | `halves_more_than_the_pairing_window_apart_never_pair` |
| Cross-Space halves never pair | `halves_from_different_spaces_never_pair` |
| Two tracked departures / one successor | `two_tracked_departures_with_one_successor_never_merge` |
| One departure / two admissible successors | `one_departure_with_two_admissible_successors_never_merges` |
| Two staged same-app successors, one Ready | `two_staged_successors_with_one_ready_never_merge` |
| Pending edge vs same-frame conflicting edge | `a_pending_edge_and_a_new_competing_edge_never_first_win` |
| Transition inside 200 ms suppresses its burst | `a_space_transition_suppresses_the_halves_inside_its_settling_window` |
| Transition read late still suppresses | `a_space_transition_read_late_still_suppresses_the_halves_it_caused` |
| Delayed reset `now-300ms`, halves at `reset+50ms` | `a_delayed_transition_still_suppresses_halves_timestamped_after_it` |
| Transition for another Space suppresses globally | `a_transition_for_another_space_still_suppresses_this_spaces_halves` |
| Handover after the settling window still pairs | `a_space_transition_does_not_suppress_a_later_handover` |
| Public `SpaceChanged` in a mixed batch discards halves | `a_public_space_changed_discards_halves_in_the_same_batch` |
| Source Entity/native id recycled between leave and join | `a_source_recycled_between_leave_and_join_never_binds` |
| A→B→A rapid rounds consume each round's halves | `alternating_native_tabs_consume_each_rounds_halves` |
| Foreign-app join cannot steal a valid handover | `a_foreign_application_join_cannot_steal_a_valid_handover` |
| Foreign departure named first does not shadow the committing edge | `a_foreign_edge_does_not_shadow_the_committing_edge` |
| Foreign staged successor admits after the intake grace, not the TTL | `a_foreign_staged_successor_admits_after_the_intake_grace` |
| Reset beside a public `SpaceChanged` survives the lifecycle discard | `a_reset_beside_a_space_changed_survives_the_lifecycle_discard` |
| No-evidence ordinary admission, no new timer | `a_staged_surface_without_any_evidence_is_admitted_as_its_own_window` |

Every one of the 25 passed the first run once the mock-fidelity issue above was
corrected; no production failure was found, so nothing was reported to the
runtime owner as a defect.

## Limits

* The 200 ms settling bound is asserted with synthetic instants, not a real
  Space switch: producing a real burst means switching the operator's Space, so
  the guard's *direction* is covered, not its measured value.
* Two same-app successors where one is merely *waiting* on native membership is
  approximated by `omit_window_from_application_inventory` (an incomplete
  inventory read), not by a slow readback.
* A mixed-batch reset is only covered beside a public `Event::SpaceChanged`
  (`a_reset_beside_a_space_changed_survives_the_lifecycle_discard`); the
  wait-next-frame competitor case lives in `space_pairing.rs`.
* No `--test-threads=1`, no sleeps, no full-suite run in this change. Coverage
  here is not a substitute for `cargo test -p spool` at handoff; the root owns
  the final full suite, build and desktop verification.
