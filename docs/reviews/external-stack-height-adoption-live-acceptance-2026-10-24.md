# External stack-height adoption live acceptance

Date: 2026-10-24; cohort-correct repair verified 2026-10-25. Target: `e617d46`
plus the Custom content-total fix in this change. Scope: a real top-edge height
drag on a two-item stack whose native floors make content taller than the
viewport, cohort-correct initialization and native-floor projection, SkyLight
notification/Space stability, display inventory, cleanup, and restoration of
the user's live layout.

## Environment and method

- Spool `0.4.4 (LuaJIT)`, rebuilt from the working tree and run on the live
  desktop as PID `52515`.
- One physical built-in Display: id `1`, 1470 x 956 points
  ([display inventory](evidence/external-stack-height-adoption-2026-10-24/01-display-inventory.json),
  [system profiler](evidence/external-stack-height-adoption-2026-10-24/88-system-profiler-displays.txt)).
- A temporary `NSWindow` application exposed two standard, resizable windows.
  Probe A declared `contentMinSize=(400,200)` and
  `contentMaxSize=(900,2000)`; probe B declared
  `contentMinSize=(400,800)` and `contentMaxSize=(900,1200)`. Their observed
  padded slot floors were 240 and 840 points. The probe source is retained as
  [probe.m](evidence/external-stack-height-adoption-2026-10-24/probe.m) and
  [Info.plist](evidence/external-stack-height-adoption-2026-10-24/Info.plist).
- The two probes were ordered `[A, B]`, stacked, and B was focused. Balanced
  projection was `[840,840]`, content height `1680`, in the 914-point viewport.
- A separate `CGEvent` helper dragged B's real top edge from `y=112` toward
  `y=2`. AppKit clamped the top edge at the menu bar boundary, producing a
  922-point outer-frame target. The input helper is retained as
  [drag_top_edge.m](evidence/external-stack-height-adoption-2026-10-24/drag_top_edge.m).
- Values below are from `spool space layout inspect` and
  `spool window inspect`; JSON snapshots preserve weights, effective heights,
  content height, scroll offset, desired/presented/observed geometry, and
  realization state.

## PASS/FAIL matrix

| Check | Result | Evidence and observed values |
| --- | --- | --- |
| Initial pre-fix reproduction | **FAIL (defect confirmed)** | At `e617d46`, B's feasible 922-point top-edge target was accepted into raw weights (`A=0.9023809524`, `B=1.0976190476`) but the Custom projection fell to `[240,840]`, content `1680 -> 1080`, and B read back at 840. This proves the old test only checked raw weights, not realization. [layout](evidence/external-stack-height-adoption-2026-10-24/34-layout-after-external-drag.json), [B geometry](evidence/external-stack-height-adoption-2026-10-24/35-probe-b-after-external-drag.json) |
| External top-edge adoption after fix (prior live session) | **PASS** | The same live drag retained raw weights `A=0.9023809524`, `B=1.0976190476`; Custom projection remained `[757,923]`; content stayed `1680`; scroll offset settled at `766`; B desired/observed was `923` at `y=29/34`, one point of integer rounding from the 922 target. [balanced baseline](evidence/external-stack-height-adoption-2026-10-24/46-layout-before-fix-drag.json), [drag](evidence/external-stack-height-adoption-2026-10-24/50-fix-external-top-edge-drag.txt), [settled layout](evidence/external-stack-height-adoption-2026-10-24/59-layout-final-after-fix-drag.json), [B readback](evidence/external-stack-height-adoption-2026-10-24/60-probe-b-final-after-fix-drag.json) |
| Current-build two-item behavior | **PASS (mock system path)** | The current-tree system regression starts from Balanced `[840,840]`, content `1680`, drags B's top edge to 922, and ends with Custom content `1680` and effective slots within one rounding point of `[757,923]`; both realized frames equal the projection. See [current verification](evidence/external-stack-height-adoption-2026-10-24/105-verification-current.txt). |
| Cohort-correct Balanced -> Custom initialization | **PASS** | Three retained items with the middle item ineligible and floors `240/2000/840` initialize from the participating 1680-point Balanced projection, not the all-item 6000-point projection. General adoption and user resize both request `[758,922]`, project effective `[757,923]`, and retain content `1680`. Excluded raw weight remains `1.0`. |
| Non-ratcheting native floors | **PASS** | Raising the participating first floor from 240 to 900 raises projected content `1680 -> 1740` while the authored Custom total stays `1680`; dropping it back restores content `1680` and effective `[757,923]`. The excluded 2000-point floor never contributes, and raw weights are unchanged. |
| Ceilings still bound Custom content | **PASS** | A retained Custom total of 1680 with effective ceilings `[1000,500]` projects content `1500`, proving ceilings are applied after `max(custom total, participating floors)`. |
| Current-build live rerun | **Unavailable, not claimed** | A 2026-10-25 live attempt started the current build and launched the retained probes, but WindowServer reported no `NativeWindowSizeRange` for either probe (`null` in [layout](evidence/external-stack-height-adoption-2026-10-24/102-live-attempt-balanced-no-native-floor.json)), so the required 240/840 floors and 1680-point content could not be reconstructed. No new live adoption claim is made; probes were terminated and the pre-run layout restored. [attempt record](evidence/external-stack-height-adoption-2026-10-24/99-live-rerun-attempt.txt), [restored layout](evidence/external-stack-height-adoption-2026-10-24/103-live-attempt-layout-restored.json). |
| Native constraints respected | **PASS** | The probe reported the explicit AppKit constraints and Spool observed slot floors 240/840. The realized heights stayed above both floors; the content overflow remained scrollable rather than squeezing either item. [native probe state](evidence/external-stack-height-adoption-2026-10-24/58-appkit-after-fix-drag-settled.json), [constraint layout](evidence/external-stack-height-adoption-2026-10-24/59-layout-final-after-fix-drag.json) |
| SkyLight notification/Space stability | **PASS** | Probe A moved Space `1 -> 400 --stay`, Space 400 was focused, Space 1 was restored, then A moved `400 -> 1 --stay`. The daemon PID remained `52515`; no `ERROR`/`FATAL`, panic, abort, weak-reference, or `SLSWindowManagementFallbackBridge` record appeared after startup; no new crash report was written. [PID before/after](evidence/external-stack-height-adoption-2026-10-24/75-skylight-pid-comparison.txt), [hidden-Space state](evidence/external-stack-height-adoption-2026-10-24/68-spaces-focused-hidden.json), [returned-Space state](evidence/external-stack-height-adoption-2026-10-24/71-spaces-after-return.json), [error scan](evidence/external-stack-height-adoption-2026-10-24/90-skylight-error-scan.jsonl), [new crash reports](evidence/external-stack-height-adoption-2026-10-24/91-new-crash-reports.txt) |
| Multi-display acceptance | **Unavailable, not claimed** | Only one physical Display was present. Live per-display offset, hotplug, and display-resize coverage was not fabricated; the existing mock suite remains the evidence for those cases. [display inventory](evidence/external-stack-height-adoption-2026-10-24/01-display-inventory.json), [profiler](evidence/external-stack-height-adoption-2026-10-24/88-system-profiler-displays.txt) |
| Probe cleanup | **PASS** | Probe process and temporary probe directory were removed; the final live window list contains zero `com.wxxxcxx.spool-height-probe` windows. [final windows](evidence/external-stack-height-adoption-2026-10-24/86-final-windows-restored.json), [probe count](evidence/external-stack-height-adoption-2026-10-24/96-probe-window-count-final.txt) |
| User layout restoration | **PASS** | The final logical layout matches the pre-run snapshot: Telegram+Chrome stack at 945 points, Balanced weights `[1,1]`, effective heights `[592,592]`, content `1184`, vertical offset `270`; Orca at `0.75` viewport width, effective 1097 points, focused. [before](evidence/external-stack-height-adoption-2026-10-24/03-layout-before.json), [after](evidence/external-stack-height-adoption-2026-10-24/85-final-layout-restored.json), [semantic diff](evidence/external-stack-height-adoption-2026-10-24/97-layout-restoration-semantic-diff.txt) |

## Defect and fix

The failure had two parts. First, too much of the model inferred the Custom
content total from all retained items or from transient native floors. Second,
native-floor increases rewrote that stored total, so later decreases could not
restore the authored extent. A three-item column with two participating
1680-point slots could therefore store the all-item Balanced content `6000` and
derive the wrong shares instead of requested `[758,922]` / content `1680`.

The fix makes `ColumnState.custom_content_height` an authored extent established
from the currently participating cohort when Balanced becomes Custom. Custom
projection uses `max(custom_content_height, eligibility-filtered policy/native
floor sum)` and then applies ceilings. The viewport is only a fallback when no
Custom extent exists. `adopt_height_for`,
`adopt_height_from_previous_for`, and `resize_height_for` preserve an existing
Custom total and seed it from the participating projection when entering
Custom. The explicit viewport passed with the edit is used for both projection
and Balanced-to-Custom seeding; stored viewport context is not treated as
evidence. Native floor observations raise or lower only the projected extent;
they never rewrite `custom_content_height`. Ordered-out items retain their raw
weights, Balanced retains common-height solving, Equalize clears the custom
total, and split/unstack copies it so the extent is not lost.

The former P2 alignment gap in `src/ecs/reconcile.rs` /
`src/ecs/alignment.rs` is fixed. Readback alignment now solves against the
eligibility-filtered projected content extent and its participating cohort,
including when native ceilings make that extent shorter than the viewport.
Regressions cover projected content both above and below the viewport, plus an
ordered-out sibling whose raw weight and native floor stay excluded from the
conversion. No alignment follow-up remains for this constrained case.

## Verification

Current command output is retained in
[105-verification-current.txt](evidence/external-stack-height-adoption-2026-10-24/105-verification-current.txt).

- `cargo fmt --all --check`: pass.
- `cargo clippy -p spool --all-targets -- -D warnings`: pass after final edits.
- `cargo test -p spool`: 1557 passed, 2 ignored, 0 failed.
- Targeted regression:
  `cargo test -p spool -- ecs::layout::height::tests::` passed 19 tests,
  including the live-shaped 840 -> 922 case, participating-cohort
  initialization through general adoption and resize with divergent stored and
  explicit viewports, native-floor rise/drop, ceilings, and Custom split/unstack
  preservation.
- System-path regression:
  `cargo test -p spool -- tests::height_intent::` passed 11 tests, including
  `external_top_edge_resize_realizes_above_viewport_with_constrained_content`
  and the ordered-out cohort adoption cases.
- `git diff --check`: pass.

## Changed files

- `src/ecs/height_intent.rs`
- `src/ecs/layout_intent.rs`
- `src/tests/height_intent.rs`
- `docs/reviews/README.md`
- `docs/reviews/external-stack-height-adoption-live-acceptance-2026-10-24.md`
- `docs/reviews/evidence/external-stack-height-adoption-2026-10-24/`
