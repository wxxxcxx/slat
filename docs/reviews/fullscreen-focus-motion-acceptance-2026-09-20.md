# Fullscreen restoration focus and motion: coordinator review

Status: focus fix accepted with bounded native evidence; generic motion fix
accepted in code/tests. Fullscreen-exit motion is not fully verified on hardware.

Baseline: `/tmp/spool-admission-motion-baseline/files`. This review covers the
focus/motion follow-up, not every pre-existing dirty change in the checkout.
Contract: [placement, focus and motion plan](window-admission-order-focus-motion-plan-2026-09-20.md).

## Scope and decisions

- Preserve focus-anchored ordinary insertion, including explicit overrides.
- Preserve native focus on the restored window; do not add a late corrective
  focus request after layout admission.
- Derive motion through the shared desired/presented frame pipeline. No
  fullscreen-specific tween, duration, or additional identity heuristic.
- The paired Space handover identity rule is unchanged.

## Focus review

The Space activation observer previously restored remembered focus before the
restored window's native focus observation reached the coordinator. The fix
consults native focus and native Space membership first. Positive membership
preserves continuity; failed reads remain unknown rather than authorizing a
historical focus request. The lookup verifies the tracked window's parent app.
It does not establish a new cross-surface identity.

Review caught and corrected a draft using projected focus, a draft classifying
failed membership reads as elsewhere, and a vacuous failure-path assertion.
The resulting regressions cover restored focus, failed AX focus, failed Space
membership, and original entity/incarnation with one strip membership.
The existing explicit-intent early return is unchanged; no new discriminating
regression for that guard is claimed.

Worker evidence: [focus result](fullscreen-restoration-focus-result-2026-09-20.md).

## Motion review

Ordinary restoration already uses generic motion when the restored frame is
observed before admission. The remaining timing issue is
crediting elapsed time from before a newly created presentation transition.
The fix excludes that interval at the system boundary while keeping
ongoing retargets advancing normally. Previous-frame estimates and changes to
the pure interpolator were rejected. The regression asserts Bevy's actual
250 ms clamped delta, an unchanged birth sample, an intermediate next 16 ms
sample, and eventual convergence. A separate continuously changing target
control verifies ongoing retargets still advance. The fullscreen scenario
records native write attempts from a distinct restored frame.

Seven existing temporal expectations now wait one additional presentation tick;
their geometry, suspension, and layout assertions remain intact.

## Independent combined validation

- `cargo test --workspace`: 1344 passed, 2 existing ignored; Spool itself
  1212 passed. No failures.
- `cargo fmt --check`, `git diff --check`, and `cargo build -p spool`: passed.
- Final `cargo clippy --workspace --tests`: exit 0, only the pre-existing
  `events.rs:36` documentation warning. The final 11 motion-module tests passed
  after test-only lint cleanup; formatting passed again.
- Approved daemon SHA-256:
  `b47a1e6a27179ff75bbf8abf37bcfbae52920a33db352d2e18530344c48b216d`;
  mapped inode must be `99891156` after restart. No runtime changes are allowed
  during live verification.

Raw logs: [acceptance evidence](evidence/fullscreen-focus-motion-acceptance-2026-09-20/).
The runtime delta is limited to `workspace.rs` and `window_frame.rs`; tests
change in `interaction.rs`, `mocks.rs`, `window_state_sync.rs`, and
`window_frame_architecture.rs`. Ordinary placement in `layout.rs`/`triggers.rs`
has no new delta against this task's baseline.

## Native evidence requirements

The live worker must bind the running executable to the approved build and use
owned fixtures. Global focused application/window must be sampled separately
from the fixture application's remembered AX focus. Native window IDs must come
from native APIs, never inferred from matching geometry. Missing samples remain
unknown. Actual frame writes and intermediate native frames, not a final
screenshot or estimated sampling rate, determine motion acceptance.

## Bounded native findings

Two owned-Ghostty fullscreen roundtrips were performed, with no third attempt.
Round 1's fixture was already almost full-width and its sampler did not cover
the complete exit, so it cannot establish exit animation continuity. Its trace
does record a small post-exit intermediate write: x=4 -> 19 while desired x=28,
then final x=4 as the layout target moves. This is useful write-path evidence,
not complete visual proof.

Round 2 covers 44.998 seconds and 10660 valid systemwide focus reads. Every read
names PID 18508 / WID 78341, the restored fixture. No stale-window focus switch
was observed. Median sample interval is 4.149 ms, p95 5.376 ms, maximum 70.080 ms;
this sampled evidence does not exclude a transient entirely inside a gap.

The second return frame is `(86,38,948,1032)` and stays unchanged after native
restoration. Intermediate movement earlier in the series occurred before
fullscreen entry, so it is not counted as exit animation. The test therefore
does not prove a distinct restored-to-layout animation on hardware. The timing
defect is proven by regressions, but is not claimed as the confirmed cause of
the user's original visual symptom.

Independent raw-series analysis:
[round 2 analysis](evidence/fullscreen-focus-motion-acceptance-2026-09-20/round2-independent-analysis.json).

The [live report](fullscreen-focus-motion-live-result-2026-09-20.md) and
[mapped-binary proof](evidence/fullscreen-focus-motion-live-2026-09-20/running-binary.json)
bind the run to daemon PID 15384 and the approved inode/hash. The coordinator
compared the archived operator inventories: no difference. Both owned fixtures
were cleaned up. The updated development daemon remains running with the
diagnostic log filter used for this verification.

Both OMP tasks settled; terminal release retained the user-owned/external panes
without stopping their processes. No commit or merge was made.

Earlier admission-specific default-width/old-stack assertions are outside this
follow-up's new evidence; this report does not upgrade their verification status.
