# Review record — Item #170 third round (dismiss becomes hide)

Base: `af118f96`. Commits: `efa50d27` (hide + explicit retire), `27c80916` (review follow-up).
Reviews run as two parallel `reviewer` subagents against `git diff af118f96...HEAD`.

Raw reports:
- Standards axis: `/Users/W/.pi/agent/sessions/--Users-W-.orca-workspaces-spool-impl-170-dismiss-hide--/subagent-artifacts/c87b5bbf-d8a4-4ad4-bf01-67982f2c2e51_reviewer_output.md`
- Spec axis: `/Users/W/.pi/agent/sessions/--Users-W-.orca-workspaces-spool-impl-170-dismiss-hide--/subagent-artifacts/f5d6f821-556a-423c-88a0-0236261693e1_reviewer_output.md`
- The exact diff both reviewed: `/tmp/review-170-diff.txt` (regenerated before the follow-up commits, so the second commit's hunks were reviewed by reading the tree).

## 规范 (standards axis, raw)

> Reviewed `/tmp/review-170-diff.txt` (19 files, efa50d27).
>
> Correct: written limits hold (no file crosses 500 production / 1000 test lines, no added line >120, no new modules, test target keeps its `#![cfg_attr(test, allow(...))]`, no `unwrap/panic` in new production code); the probe extraction `assert_standin_lifecycle` is a named seam rather than a grown caller; the three new semantics (hide, retire, leave-management) are pinned at `standin_host/tests/presentation.rs`.
>
> Findings: (1) stale `retire` doc in `proxy.rs` still said "this is what dismissal does today"; (2) the domain `StandInPresenter::retire` and daemon `EngineStandIns::retire_standin` both default to `dismiss`, and `ManagedStandIns` inherited that default; (3) `retire_standin(WindowId)` vs `retire(StandIn)` are the same action at two layers (Mysterious Name); (4) eight call sites restate the same ADR-0024 rationale (Duplicated Code); (5) `retain_presented` reimplements `retire` + screenshot removal (Duplicated Code); (6) the changed routing was unasserted because the engine fake did not override `retire`; (7) `lifecycle.rs` test name still said "destroys"; (8) `ensure_standin`'s doc paragraph sat inside `snapshot_picture_installed`'s comment.
>
> Verdict: OK with notes, no hard-standard violations.

## 规格 (spec axis, raw)

> Reviewed `/tmp/review-170-diff.txt` against the ticket.
>
> Correct: dismiss is now a hide (`port.rs` → `hide` → `proxies.hide`, `windows`/`snapshot_picture` survive); `retire` is the only destroy path and `settle(Hide)` routes through `dismiss`; `apply_content(Snapshot(None))` still keeps the picture; the screenshot cache survives `forget_presentation` and is cleared only by `retain_presented` and shutdown; eight converted sites each have a real Space-change justification; the required tests exist at both seams.
>
> Findings: (a) the new `debug_assert` in `hide` could panic a debug daemon when a present failed before creating the platform window; (b) over-retire: `dismiss_misplaced_standin` retired for both `StandInMismatch::Space` and `::Rect`, while ADR-0038 §5 permits retire only for a wrong-Space binding; (c) classification asymmetry inside `finalize_interrupted_transition` (one branch retired, the other hid); (d) stale docs (`proxy.rs`, `traits.rs`, domain `retire` doc claiming "exactly two paths").
>
> Notes: no P1–P4 capture-chain or ADR text touched; the probe edit is assertion-only and was not run; the uncommitted evidence JSON carries no gate evidence in `af118f96..HEAD`.
>
> Verdict: OK with notes.

## 修复记录

| Finding | Fix | Where |
| --- | --- | --- |
| Standards (1), spec (d): stale "ticket 07" / "dismiss clears the cache" docs | rewritten to the resident-proxy rule | `spool-platform/src/proxy.rs`, `spool-platform/src/system_standin/presenter.rs`, `spool-daemon/src/standin_host/traits.rs`, `spool-domain/src/standin/presenter.rs` |
| Standards (2)(3): two retire names, one hiding by default | dropped `EngineStandIns::retire_standin`; `StandInPresenter::retire` is the single destroy API and `ManagedStandIns` overrides it explicitly; the default remains only for presenters without resident proxies | `spool-daemon/src/standin_host/{traits,presenter,engine}.rs`, eight call sites |
| Standards (4): repeated ADR-0024 comments | one-line comments at the sites, full rationale in `retire`'s doc and `dismiss_misplaced_proxy` | eight `engine_host` call sites |
| Standards (5): `retain_presented` duplication | `self.retire(id)` + explicit `last_screenshots.remove(id)`; `forget_managed_window` deleted | `spool-daemon/src/standin_host/engine.rs`, `managed.rs` |
| Standards (6): routing unasserted | engine fake records `retire:N`; nine `engine_host` tests now assert `retire:N` on Space-change paths (rules moves, container/Space membership, pending rebuild, display-change rebuild, settled-pass budget, misplaced stand-in ×2, transition Space mismatch), while `a_second_rect_mismatch_dismisses_and_rebuilds_from_the_cached_rect` still asserts `dismiss:N` | `engine_host/tests/support/standins.rs` + nine test files |
| Standards (7): stale test name | renamed to `dismiss_invalidates_inflight_work_and_hides_the_stand_in_exactly_once`; ledger records the rename and its replacement evidence | `standin_host/tests/lifecycle.rs`, `.scratch/rust-core-rewrite/test-ledger.toml` |
| Standards (8): misplaced doc | `ensure_standin`'s paragraph moved onto `ensure_standin` | `spool-platform/src/system_standin/presenter.rs` |
| Spec (a): `debug_assert` panic risk | assert removed; `hide` of a never-created proxy is a no-op and the doc says why | `spool-platform/src/system_standin/presenter.rs` |
| Spec (b): over-retire on a rect mismatch | `dismiss_misplaced_proxy` retires only for `StandInMismatch::Space`; a `::Rect` mismatch hides (same Space) | `engine_host/standins/space.rs`, `space_rebuild.rs` |
| Spec (c): transition branch asymmetry | the cover-only interruption hides (its Space did not change, it only left the visible set); both branches now hide | `engine_host/transition/host.rs` |

Accepted without a code change:
- The engine fake models hide by removing its own "presented" entry; the daemon's `presented_rects` already drives `stand_in_at`, so the two stays separate.
- Some engine_host code paths call `StandInPresenter::dismiss` directly through `self.standins.as_mut()` (transition landing, maximize lifecycle). Those calls now hide too, but they bypass `ManagedStandIns` bookkeeping; that predates this ticket and changing it is a separate slice.

Gates on `27c80916`: `cargo test --workspace` 1967 passed / 0 failed, `./scripts/check` green, `./scripts/test-e2e` green.
