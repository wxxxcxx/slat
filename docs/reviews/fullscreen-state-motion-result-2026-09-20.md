# Fullscreen exit ordinary placement: state-derived motion result

Date: 2026-09-20. Scope: OMP animation worker delta against
`/tmp/spool-admission-motion-baseline/files`. Task: reproduce the reported hard
jump after macOS restores its windowed frame, prove or disprove it at the shared
presentation seam, and make animation derive from state rather than a
fullscreen-specific exit tween.

Baseline `cargo test -p spool`: 1210 passed, 2 ignored. Final: **1212 passed, 0
failed, 2 ignored**. `cargo fmt --all --check` clean. `cargo clippy -p spool
--tests` clean except the pre-existing `src/events.rs:36` doc-markdown warning.

## What was changed

`src/ecs/window_frame.rs`

- `animate_presented_window_frames` now samples **zero delta** on the tick that
  creates or rebases a transition, instead of consuming the frame delta that
  measures the interval before that transition existed. `FrameTransition` itself
  is untouched and still pure. An in-place retarget keeps consuming its own
  delta, so sustained changes (a resize gesture, a strip reflowing while a
  neighbour settles) stay progressive.
- New tests inside the existing `window_frame.rs` test module (no new module
  registration required).

`src/tests/mocks.rs`

- `MockState` records every native geometry write in submission order
  (`frame_write_log`, `FrameWrite::{SetFrame, Reposition,
  ResizePreservingOrigin}`) and exposes `frame_write_series` /
  `requested_frame_series` / `clear_frame_write_log`. Existing counters are
  unchanged; this only adds observation.

`src/tests/window_frame_architecture.rs`, `src/tests/window_state_sync.rs`

- Seven tests needed one more settling frame because a freshly created
  transition now begins on the tick after its creation. Each change is exactly
  `pump_frames(2)` → `pump_frames(3)` (or `1` → `2` in
  `suspended_animation_commit_recovers_through_bounded_reconciliation`), with a
  comment where the reason is not obvious. No assertion's *expected value* was
  weakened, and no test was deleted. These files are outside this worker's
  nominal ownership; the change is mechanical and is called out here for review.

Not changed: `src/ecs/layout.rs`, focus modules, `triggers.rs`, `src/ecs.rs`,
`src/tests/interaction.rs`, `src/ecs/workspace.rs`.

## Verified

### 1. The primary native ordering is already correct — no defect reproduced

Fixture: three windows, a native fullscreen Space `TEST_WORKSPACE_ID + 100`,
entry then exit with animation at rate 8. On exit macOS has already restored a
windowed rectangle `(900,600)-(1400,1000)` distinct from both the stale
fullscreen observation `(0,20)-(400,768)` and the layout target
`(524,20)-(1024,768)`.

Raw write series, `test ecs::window_frame::tests::fullscreen_exit_motion_is_derived_from_restored_state_not_a_snap`
(the `PROBE` print has since been removed; this is the recorded output):

```
fullscreen=(0,20,400,768) restored=(900,600,1400,1000)
origin=(900,600,1400,1000) desired=(800,20,1300,768)
step=(845,281,1345,872) target=(524,20,1024,768) n=8
```

Eight native writes; the first is a derived ease-out step, strictly inside the
origin/desired pair, not the target, not the raw restored rectangle, and not the
stale fullscreen frame. Presentation converges on the exact target. **The generic
animation is correct for this ordering**, which is the outcome the task wanted:
no fullscreen-specific trigger, timer, coordinate path or custom duration was
added.

### 2. The transition birth-delta defect is real, and the new test discriminates

`FrameTransition::advance` credited the whole frame delta on the tick that
created the transition. That delta measures the interval *before* the transition
existed, so one long stall consumes the ease-out. Bevy caps `Time` deltas at
`Time<Virtual>`'s `max_delta` of 0.25 s, and at rate 8 the factor is
`1 - e^(-2) ≈ 0.865` — most of the distance in a single tick.

Falsification (production seam mutated to always snap — reverted):

```
first write: (800,20,1300,768)  == desired  ->  FAILED
  "the first write must be a derived step, not the desired frame itself (a snap)"
```

Falsification of the large-delta test with the fix removed (`delta = time.delta_secs_f64()`):

```
birth tick must not consume the idle second ... left: (0,20,919,768)  right: (0,20,400,768)
```

i.e. unfixed code covers 519 of 600 px (86.5%) in one tick; fixed code holds at
the origin for the birth tick and then advances by its own 16 ms frame. The same
test asserts convergence to the exact target afterwards, so the rule delays the
animation by one frame rather than disabling it.

The discriminating test asserts the *actual* observed `Time` delta
(`stall_delta ≈ 0.25`) rather than an assumed one — the harness pins
`TimeUpdateStrategy::ManualDuration(100ms)`, so an earlier `advance_by`-based
version of this test silently proved nothing.

### 3. A native rectangle change does not splice into a running transition

While a window animates, a foreign native rectangle `(700,500)-(1500,900)`
neither becomes a presented frame nor replaces the transition origin; the series
keeps its own origin and keeps converging. This is the regression guard for the
class of jump the user described.

### 4. A continuously retargeted transition still advances

Ten consecutive target growths never reach the target, so the transition is
rebased every tick; presentation still advances. This is the control that
distinguishes "birth tick samples zero" from "retarget restarts the animation",
which is the failure mode that would freeze a sustained gesture.

## Unverified / not reproduced

- **The reported user-visible jump is not reproduced by any ordering tested.**
  In both the "restored frame observed before admission" and the
  "admission first, native restore later" orderings, the seam derives a
  progressive transition. The birth-delta defect above is real and is a
  plausible cause of a *single* hard jump under a stall, but no test here
  demonstrates it on the real desktop.
- **No live evidence from this worker.** Every claim above is from the mock
  `WindowManager` and scheduled systems. A separate OMP dispatch owns the
  combined native verification after the coordinator's final build; see the
  [coordinator acceptance](fullscreen-focus-motion-acceptance-2026-09-20.md).
- The late-native-restore ordering produced a *size* discontinuity in an early
  probe. That probe drove a synthetic `os_move_window` while the window was
  mid-animation and is not a production path; it is not claimed as a finding.
- No claim is made about native focus here; that is the other worker's scope.

## Notes for review

- The seven one-frame test adjustments are the only behavioural expectation
  changes outside `window_frame.rs`. The coordinator authorized these temporal
  expectation edits. Previous-frame credit was rejected because that duration
  also predates the new transition and can itself be a long stalled frame;
  passing the current suite does not make that estimate correct.
- `MockState::frame_write_series`/`requested_frame_series` are new
  `pub(crate)` observation seams; they add no production behaviour.
