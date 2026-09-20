# Fullscreen exit ordinary placement: coordinator acceptance

Date: 2026-09-20. Scope: OMP delta against `/tmp/spool-fullscreen-layout-baseline/files`.
Decision: implementation direction accepted; complete acceptance withheld pending evidence.
No reproducible runtime defect was established by this review. No runtime code was changed.

## Standards

No hard project-standard violations in the three changed source files. Existing
ECS admission markers are reused; no direct FFI, synthetic lifecycle, identity
fallback, snapshot or timer was introduced. The helper remains narrowly scoped.

Non-blocking terminology: CONTEXT defines Window Admission as tracking eligibility;
this operation is ordinary defaults/layout placement for an already tracked entity.

## Spec

1. **P2 — default width/placement and stack contract lacks discriminating coverage.**
   `src/tests/interaction.rs:3777` assigns Absolute(317), but the final assertions
   never read returned width intent. There is no stack fixture or explicit
   configured insertion/default-width comparison against a fresh window. The
   `index != 0` assertion at line 3847 also passes for arbitrary append behavior.
   Add a focused comparison under explicit rules, asserting inherited/default
   intent, ordinary insertion, detached stack membership and unaffected siblings.
2. **P2 — identity continuity and idempotence are not asserted.** The test finds an
   entity again by native ID at line 3810. One strip containing that newly found
   entity does not prove it is the original Entity/incarnation or exclude another
   tracked entity outside strips. Save the original identity, compare after exit,
   check duplicate entities and repeat reconciliation without layout changes.
3. **P2 — reported verification exceeds retained evidence.** The implementation
   report says the unit test asserts column intent and same entity; it does not.
   Saved live JSON contains native WID/PID, not ECS entity/incarnation. The report's
   fresh-window width 1912 versus returning width 956 does not prove equal policy
   inputs/outcomes. Correct the claims and provide traceable evidence before
   treating the complete contract as passed.

The implementation does route the existing entity through WindowDefaultsPending
and ordinary defaults/placement. It no longer inserts at the saved source index.
Remaining saved index data has a real hidden-window reassignment caller, so keeping
it is consistent with the plan's explicit exception. Native-tab identity is untouched.

## Independently verified

- `cargo test -p spool -- fullscreen`: 38 passed.
- `cargo test --workspace`: 1336 passed, 2 ignored, no failures.
- `cargo fmt --check` and `git diff --check`: passed.
- `cargo clippy -p spool --tests`: passed with pre-existing events.rs:36
  doc_markdown warning only.
- Available original live JSON records WID 77370/PID 95675 on Space 1, then 791
  with commit suspended, then Space 1 with commit suspension released and a
  confirmed observed frame. This supports a Spool-observed round trip, not all
  claimed native/identity/default-policy assertions. This review performed no GUI run.
- Current disk binary SHA256 is
  `1dc54575bd5b033795bf30b54764c3687add41be07aeeb8f94375ef60c170e67`, inode 99763326.
  Running PID 92296 has executable inode 99755845, consistent with OMP's reported
  pre-comment build. The report says only documentation changed afterwards;
  a current disk hash alone does not prove the historical running-image hash.

The suspected AX-fullscreen-lag deadlock was rejected after tracing the existing
topology heartbeat and its passing no-final-event regression; it is not a finding.

Evidence is archived under
[evidence/fullscreen-exit-admission-acceptance-2026-09-20](evidence/fullscreen-exit-admission-acceptance-2026-09-20/):
exact reviewed source delta, independent test/Clippy logs and available original JSON.

Standards: 0 hard findings; Spec: 3 evidence/coverage findings, worst severity P2.
OMP implementation attempt is complete; full acceptance remains withheld. No merge/commit.
