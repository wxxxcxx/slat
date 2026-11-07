# Native tab switch: Bar key identity diagnosis (OMP, 2026-09-20)

Status: bounded subtask complete. Result: **1 RED invariant + 1 GREEN bug
characterization**. No production source edited; no daemon built, restarted, or
commanded.

## Scope

Coordinator bounded this subtask to one question and one regression, then
directed the redirect twice (stop source exploration; use the shared target
cache for `cargo test` only). Border evidence was already established by root's
live replay; I did not re-run it.

Question: **does a native WID replacement change the Bar animation key even
when the entity, column and rect are stable?**

## VERIFIED

`VisualItem::key()` keys a window item by the **native window id**:

- `src/bar/motion.rs:44-54` — `ItemKind::Window { window_id, .. } => (1, window_id)`;
  the tuple is `(space_id, kind, id)`.
- `src/bar/state.rs:184` — `BarWindow { id: window.id(), .. }` (native id).
- `src/bar/layout.rs:1008, 1063, 1081` — `ItemKind::Window { window_id: window.id, .. }`.

`replace_target` keeps the entity/column/intent but swaps in the successor's
native id:

- `src/ecs/handover.rs:306-359` — replaces only the `Window` component on the
  continuing entity, then logs `"rebound native target from Space handover
  without editing layout"`.

`BarMotion::advance` treats an absent old key as an exit and an unmatched new
key as an entry:

- `src/bar/motion.rs:265-279` — old key not in target ⇒ fades to
  `opacity = 0.0` and slides to `entry_rect(old, &self.target)`.
- `src/bar/motion.rs:280-287` — target key not in `from` ⇒ starts at
  `opacity = 0.0` and `entry_rect(target, &self.from)`.
- `src/bar/motion.rs:301-314` — `entry_rect` anchors to the **last** painted
  window of that Space.

So an ID-only handover is indistinguishable from "old icon left, new icon
arrived": the Bar animates a duplicate, fades, and slides between neighbours —
the reported icon drift.

## Fixture

Isolated copy at `/tmp/spool-pres-diagnosis` (rsync of the repo excluding
`target/` and `.git/`) with two tests appended to
`src/bar/motion.rs` (`#[cfg(test)] mod tests`), lines 740-869:

- `three_icons(ids, xs)` builds one `BarLayout` with a `Space` item (space 1) plus
  three `ItemKind::Window` items at x = 10, 40, 70 in that Space. The `Space`
  item is required: without it `advance`'s old-item loop hits
  `self.target.space_rect(..).is_none()` (`src/bar/motion.rs:271`) and skips the
  departing key entirely.
- Baseline `ids = [1, 2, 3]`, x = `[10, 40, 70]`. Target `ids = [1, 22, 3]`, the
  **same** x's — only the middle native id differs.

Command (shared cache, test only, as authorized):

```
cd /tmp/spool-pres-diagnosis
CARGO_TARGET_DIR=/Users/W/.orca/workspaces/spool/cowfish/target \
  cargo test -p spool -- bar::motion::tests::id_only_native_replacement \
    bar::motion::tests::replaced_middle_icon
```

Output: `1 passed; 1 failed; 0 ignored; 1218 filtered out` (log:
`/tmp/spool-pres-diagnosis-barmotion-red.log`).

## RED — the invariant failure

`bar::motion::tests::id_only_native_replacement_must_not_start_content_motion`
(**FAILED**):

```
panicked at src/bar/motion.rs:801:
a handover that only replaces the native ID must not animate the Bar
```

`motion.retarget(&after, now)` with identical rects sets `is_active() == true`.
No geometry changed; only the native id did. A handover is therefore presented
as Bar content motion — this is the mechanism behind the reported icon drift.
"Expected fail" is the point of the test: it pins the invariant, and the current
implementation violates it.

## GREEN — bug characterization

`bar::motion::tests::replaced_middle_icon_enters_from_the_last_icons_x_and_drifts`
(**ok**) positively characterizes the defect at t = 1 ms:

- 5 items are painted during the transition — the `Space` plus **four** window
  keys (`1`, `2`, `22`, `3`): the replacement is added before the old key
  leaves, so both halves of the same handover are drawn at once.
- both the replacement (`22`) and the outgoing key (`2`) sit strictly between
  their own slot (40) and the last icon's x (70) — the drift.
- both have `opacity < 1.0` — the replacement fades in as if newly born, the old
  key fades out as if it had left.

## VERIFIED vs hypothesis

- **VERIFIED**: the Bar animation key is the native window id, so an ID-only
  handover changes it; `BarMotion` then runs an exit + entry for what is one
  continuing frame item. Proven by the RED test against existing production
  code, not by inference.
- **VERIFIED by root (not re-run here)**: empty overlay targets during known tab-switch intervals, followed by restoration to the same rectangle. Finder has 9 gaps (32–192 ms); Ghostty has 30 (38–125 ms). This does not prove physical shrinking or pixel-level drift.
- The overlay code clears its presentation on a `None` target. A native-ID-only change at an identical rectangle does **not** cause geometry interpolation by itself. Stable keys alone cannot fix the missing-target interval.
- The unavailable/removed-observation path and temporary layout exclusion are identified code paths; this bounded Bar test does not execute or prove their per-event timing.

## Coordinator review and repair plan

The Bar regression is accepted and was independently rerun by the coordinator.
The original worker recommendation that stable keys alone also fix the border is
insufficient and is superseded by [the coordinator plan](native-tab-presentation-plan-2026-09-20.md):
A, stable presentation identity separate from the native command target; and B,
explicit bounded Pending presentation state shared by layout, Bar and overlay.
Pending preserves the existing visual slot and last confirmed rectangle without
making an unavailable native target writable or treating cached geometry as a new
observation. Only paired Space handover establishes cross-surface continuity.
No production fix was implemented in this task.

## Artifacts

- Report: `docs/reviews/native-tab-presentation-diagnosis-omp-2026-09-20.md` (this file).
- `/tmp/spool-pres-diagnosis/` — isolated copy with the two tests.
- `/tmp/spool-pres-diagnosis-barmotion-red.log` — the RED/GREEN run.
- Production source untouched; this report is the worker's only edit outside `/tmp`. Coordinator evidence artifacts are linked from the repair plan.
