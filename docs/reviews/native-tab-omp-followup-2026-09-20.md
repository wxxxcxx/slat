# Native-tab follow-up: Ghostty whole-window close residuals and bounded edge coverage

## Coordinator acceptance (2026-09-20)

Accepted as a **bounded verification report**, not a declaration that all native-tab
problems are fixed. The coordinator independently replayed the archived copies:
all 11 traces passed the identity, original-column disposal, close-verdict,
event-correlation and bounded neighbour checks. Ten cells are accepted; the
eleventh sampled close retains its dispatch-indeterminate classification.

Independent controls rejected unreadable samples, an empty lingering original
column, identity relocation, offscreen-only evidence and late neighbour motion
with the documented nonzero exits. No-argument guards, Python syntax, gzip
integrity and `git diff --check` also passed. No runtime source changed from the
pre-dispatch snapshot, so Rust tests were not rerun for these evidence-only edits.

The running binary was independently verified as `7a3fdd81…d1108`, PID 44003,
inode 99701345. Space 1 had seven columns, user Finder 71334 remained present,
and no Ghostty process using the test config directory remained. Historical
long-delay causality, complete tab-detach/Mission Control acceptance and custom
layout restoration across fullscreen remain unverified as detailed below.

Date: 2026-09-20. Workdir `/Users/W/.orca/workspaces/spool/cowfish`.
Author: dispatched OMP worker (task_5f523006fc62, dispatch ctx_179f0a7c01bf).

## Headline

**No long residual reproduced, and its historic cause is therefore still
unresolved.** Exact accounting: the matrix ran **10 cells** across five tab
pre-conditions — **8 accepted**, **1 launch failure** (`tab-close#1`),
**1 dispatch-indeterminate** (`tab-switch#0`, hotkey acknowledgement false).
Two **replacements** re-ran those two cells and both passed, giving **10 accepted
cells** (the replacements are included in that 10, not added on top). Total
sampled close runs archived: **11** — the 10 accepted cells plus the retained
dispatch-indeterminate trace. All accepted cells disposed promptly on the
current build. I am *not* claiming the earlier delays on `3ef0ce05` are
fixed: a bounded set of passing closes cannot establish that, and this run
produced no instance of the failure to analyse.

One behavioural finding surfaced in fullscreen round-trips (the window returns
with a **different column ID** while its entity survives). Its mechanism is now
**read from source** rather than guessed, and it is consistent with the existing
entry/exit contract rather than proven to be a defect: the vacated column is
deliberately not reserved, and the return path allocates a fresh column. No
pre-fix regression claim is made. Detail in
[Fullscreen round-trip](#fullscreen-round-trip-column-id-changes-mechanism-read-from-source).

## Build under test

| Item | Value |
| --- | --- |
| Binary SHA-256 | `7a3fdd81560ac40e7065c45ab2b83936b28baf33ada95f1cc9330966734d1108` |
| On-disk inode | `99701345` |
| Daemon PID | 44003 (restarted for this run) |
| Running executable | verified: `lsof` inode `99701345` == on-disk inode, hash matches |
| Logging | daemon stdout/stderr **redirected to a durable file** (`/tmp/spool-omp-followup/daemon.log`, `RUST_LOG=debug,spool=debug`) rather than a rotating PTY |

## Harness defects found and fixed

The coordinator reviews identified false-pass paths in my first probes. All were
real; each fix is in the working-tree scripts (all files here are untracked, not committed), and each was validated against an
explicit negative control.

| Defect found | Fix | Validation |
| --- | --- | --- |
| CG filtered to `w>400`, dropping narrow surfaces (audit-rejected) | keep every layer-0 surface with positive width **and** height; no threshold | whole-desktop rows retained in every sample |
| Collection exceptions became `rows=[]`, so `fixture_in_spool=false` | every sub-query returns `ok`/`error`; derived fields are `None` on failure | with a deliberately missing probe binary, `fixture_in_cg` was `None` in all samples, never `False` |
| AX baseline counted *any* window instead of the exact fixture | baseline requires the **exact WID** to be a Spool row, a real surface, and AX inventory parsed non-empty | preclosed-WID and bogus-WID runs both exit **2 INVALID** |
| PASS accepted first row absence | PASS requires **sustained** absence **and** independently observed **column removal** **and** a native close effect | enforced in `close_once.py`; a run missing any is exit 4 |
| Sampler tag-driven, so nothing sampled *during* the action | sampler is an autonomous process on its own timer, started before the hotkey | verified: 2 samples fall inside the 0.23 s action interval, one showing AX already 0 while Spool still listed the row |
| AX omission treated as definitive destruction | `decompose.py` renamed `UNSOUND-omission-as-destruction`; `correlate.py` takes native evidence **only** from daemon events | with a WID that has no events, `first_definitive_after_action_s` is `null` (exit 2), not a fabricated delay |
| Timing reported as false-precision event time | every sub-query records its interval; delays are labelled upper bounds | see interval columns in the raw samples |
| **Original column identity not tracked** | new `column_identity.py`: PASS requires the fixture to keep the column `(space, id)` it owned at baseline, so a same-ordinal relocation cannot masquerade as clean | injected-relocation control exits **1**; clean runs exit **0**; unreadable samples exit **2** |
| **No-op scenario could PASS** | `edges.py` declares an expected native change and exits 4 when it never appears | Mission Control and a tab-less detach were both correctly refused instead of passing |
| `real_surfaces()` not pid-filtered; detach expectation wrong | CG probe now takes the pid; detach expectation = the detached tab becomes a second real surface | caught by the no-op guard, which is how the tab-precondition failure surfaced |
| **Original column DISPOSAL never asserted** (identity detection was relocation-only) | new `column_disposal.py`: after the row disappears, the baseline `(space, column_id)` must be **absent**; a lingering/original-id empty column is a FAULT | injected lingering-empty original column exits **1**; all 11 real runs exit **0** with 0 lingering samples |
| **Reaction time used the sample START** | `correlate.py` now uses the fixture's spool sub-query **END** (when absence was actually known) | timing table below recomputed; e.g. none-0 reaction 0.346 s vs 0.205 s before |
| **Definitive event window too loose** (`a0-30`) | event must be `>= action` and inside the observation window; events outside are reported separately | none-0's event, previously missed, is now correctly counted at +0.233 s |
| **Missing result/input could exit 0** | `correlate.py` exits **2** on a missing result file or no definitive event; `column_disposal.py` exits 2 on unknown | no-event control exits **2** |

| **Per-run unknown never propagated** (reported repro: `unknown=1` yet exit 0) | `column_disposal.py` and `column_identity.py` now return the strictest verdict: PASS 0 / FAULT 1 / UNKNOWN 2, with no-args and empty input = 2 | reported repro now exits **2**; controls exit 2/1/1 as designed |
| **Driver verdict was self-contained** (could pass without the companion checks) | `close_once.py` now delegates to `close_verdict.py` + `column_identity.py` + `column_disposal.py` and fails if any companion is nonzero; `SPOOL_DAEMON_LOG` enables authoritative-event confirmation | companion failure propagates: a lingering-column control yields driver FAIL |
| **Reaction timing used sample start; event window too loose; missing input exited 0** | `correlate.py` uses the spool sub-query **END**, requires the authoritative event inside action→observation, and exits 2 on missing result / no event / no args | real runs exit 0; no-event exits 2; no-args exits 2; missing log exits 1 |
| **Neighbour analyzer excused all post-close drift** | bounded reflow window (only the column-disappearance transition, plus `--settle`) and a settled-tail check; unreadable → exit 2 | late-tail motion injection exits **1**; unreadable injection exits **2** |
| **Fullscreen "pairing-burst" cause was a guessed mechanism** | replaced with source-read mechanism (`reconcile_native_fullscreen` removes the member and stores the index; `move_fullscreen_window` → `insert_at` always allocates a fresh column); "product failure" and pre-fix regression claims retracted as unsupported | see the fullscreen section |

Analyzer exit contract, verified by controls: **0** clean, **1** relocation or
disposal fault or unexplained drift, **2** unknown-or-unreadable (never scored as
absence), **4** close FAIL (including unconfirmed close), **6** sampler/dead
process.

**Companion wiring.** A driver `PASS` is only emitted when the companion
analyzers also pass, so the driver cannot report success on its own weaker
criteria. `close_once.py` runs `close_verdict.py` (original owner column actually
removed; close confirmed by AX-empty AND CG-gone or an authoritative event;
>= 3 sustained absent samples), then `column_identity.py` and
`column_disposal.py`, and fails on any nonzero. Setting `SPOOL_DAEMON_LOG` lets
the verdict confirm the close from authoritative daemon events; without it, the
AX+CG condition alone must hold. Because these checks are required, an offline
re-analysis of an existing run uses the same analyzers directly rather than
trusting the stored driver result.

One further defect was caught during the matrix and fixed mid-run: a matrix code
path left `dispatch_ok` unchecked and treated AX tags as liveness, which allowed a
false PASS. That is why the current `close_once.py` re-derives liveness through
the preserved column rather than trusting tags.

### Original-column-ID reanalysis (no new close loops)

Applied to every already-collected run rather than re-running closes:

| Run | baseline column | relocations | unreadable |
| --- | --- | ---: | ---: |
| none-0 / none-1 | (1,31) / (1,32) | 0 | 0 |
| tab-close-0 / rerun1 | (1,33) / (1,41) | 0 | 0 |
| tab-switch-0 / -1 / rerun0 | (1,35) / (1,36) / (1,42) | 0 | 0 |
| tab-switch-close-0 / -1 | (1,37) / (1,38) | 0 | 0 |
| tabs3-collapse-0 / -1 | (1,39) / (1,40) | 0 | 0 |

All 11 runs: **0 relocations, 0 unreadable samples**. Combined with the
definitive-event check (all 11 exit 0), every close preserved its original column
identity and had authoritative native evidence.

### Neighbour drift — narrowly qualified

Earlier wording here claimed "0 unexplained neighbour drift" from a version of
`neighbours_omp.py` that excused **any** neighbour movement in **any** later
sample once the fixture row was gone. That could not substantiate a post-close
claim, and the coordinator rejected it. The analyser is rewritten with a bounded
window:

- **expected reflow** only in the single transition where the fixture's owner
  column actually disappears (previous sample had it, current does not), plus a
  short settle allowance (`--settle`, default 2 samples);
- **settled tail** — any neighbour movement beyond that window is unexplained and
  fails;
- unreadable samples make the run **INCOMPLETE (exit 2)**, never a silent pass.

| | Result |
| --- | --- |
| Real runs (all 11) | PASS, 0 unexplained transitions |
| Fault injection: neighbour motion in the settled tail | **FAIL, exit 1** |
| Fault injection: unreadable sample | **INCOMPLETE, exit 2** |
| No input | **exit 2** |

**Precise claim:** across the 11 sampled runs, no neighbour frame movement was
observed *before* the fixture's column disappeared, and no unexplained movement
was observed in the settled post-disposal tail at sample resolution (~0.1 s).
This is **not** a continuous-motion guarantee: the comparison is between discrete
samples, so any wobble *between* samples is unobserved, and the settle allowance
deliberately permits reflow-adjacent movement. Post-disposal reflow itself is
recorded as expected, not validated as correct layout.

## Close matrix

Five pre-conditions, two valid runs each, plus reruns for two indeterminate
cells. Every run used a **fresh isolated Ghostty** (`open -na`, own config dir,
`window-save-state = never`) and was asserted live for the exact WID before its
close.

| Scenario | Runs | Result |
| --- | --- | --- |
| fresh single window | 2 | PASS |
| add tab, close selected tab | 2 (+1 rerun) | PASS |
| add tab, switch prev, switch next | 2 (+1 rerun) | PASS |
| add, switch prev, switch next, close selected | 2 | PASS |
| add 2 tabs, select middle, close it | 2 | PASS |

Of the **11 sampled runs**, **10 are accepted cells** (`dispatch_ok=true`,
**0 unreadable samples**, sustained row absence, original owner column observed
removed, close confirmed). The 11th — the retained `tab-switch#0` trace — is
dispatch-indeterminate and is **excluded from the 10**; its replacement
`tab-switch-rerun0` is already one of the 10.

Two cells were indeterminate for harness reasons only, and both passed on rerun:

- `tab-close#1` — `LAUNCH_FAILED` (the fixture never came up).
- `tab-switch#0` — hotkey confirmation returned false with an anomalous 2.317 s
  latency, **yet the close effect and disposal were both correct**
  (`invalid_root` at 01:03:05.808 landed inside the action interval, sustained
  absence, column removed). Classified as a dispatch-confirmation artifact, not a
  product failure, and re-run to a clean PASS.

### Timing, decomposed against authoritative evidence

Delays are upper bounds from recorded intervals. Native evidence timestamps come
only from daemon events; `definitive` means policy-authoritative (WindowServer
close, audit-confirmed AX+WS absence, or invalid retained root).

| Run | Definitive event(s) | Evidence after action | Spool reaction (from query END) |
| --- | --- | ---: | ---: |
| none-0 | invalid retained root | 0.233 s | 0.346 s |
| none-1 | WindowClosed + audit-confirmed | 0.493 s | 0.374 s |
| tab-close-0 | invalid retained root | 0.239 s | 0.319 s |
| tab-close-rerun1 | invalid retained root | 0.191 s | 0.351 s |
| tab-switch-0 (indeterminate) | invalid retained root | 0.735 s | 0.287 s |
| tab-switch-1 | invalid retained root | 0.745 s | 0.342 s |
| tab-switch-close-0 | audit-confirmed | 0.466 s | 0.361 s |
| tab-switch-close-1 | WindowClosed + audit-confirmed | 0.410 s | 0.373 s |
| tab-switch-rerun0 | invalid retained root | 0.834 s | 0.246 s |
| tabs3-collapse-0 | invalid retained root | 0.772 s | 0.253 s |
| tabs3-collapse-1 | invalid retained root | 0.792 s | 0.201 s |

Both columns are **bounds from recorded observation intervals**, not event
instants: "evidence after action" is measured from the action send to the first
sample in which the definitive event was already inside the log; "Spool reaction"
is measured from that event to the **end** of the first spool sub-query that
reported the row absent. The earlier draft used the sample *start* for reaction,
which understated the true bound; that is corrected here.

Interpretation: the dominant term is the time until *native* evidence appears
(0.23–0.79 s); Spool's own reaction after evidence is 0.03–0.25 s. Nothing here
resembles the seconds-to-minutes residuals previously seen, so there is no
reproduction to diagnose.

## Bounded edge coverage

Corrected after coordinator review. Two scope errors in my first attempt:

1. **`detach` was the wrong operation.** Native-tab detach means *Move Tab to
   New Window* (Ghostty's Window-menu item), **not** `spool window
   move-to-space`. I had recorded detach as "environment unavailable" on the
   strength of `move-to-space` being refused with `fullscreen_space` — that
   refusal is irrelevant to detach. The menu item does exist and was exercised.
2. **No-op scenarios could PASS.** A scenario that changes nothing native was
   passing on an unchanged column. `edges.py` now declares an expected native
   change and exits 4 (`NO-OP`) when it never appears.

| Scenario | Result |
| --- | --- |
| Tab detach (Move Tab to New Window) | **UNVERIFIED — could not establish a two-tab precondition** |
| Native fullscreen enter/exit | **Observed**: column reallocated via fullscreen Space migration; entity preserved. Mechanism read from source; custom width / stack restoration **unverified** |
| Mission Control interruption | **UNVERIFIED — cannot engage Mission Control here** |

### Detach: unverified, with the reason recorded

The menu item is real and reachable — a direct AX press returned
`pressed 'Move Tab to New Window' (AXMenuItem) -> 0` — but **no native change
followed**, and the no-op guard correctly refused to score it. Root cause is the
precondition, not the menu item: `Cmd+T` reported `"ok": true` while creating no
second tab (`axprobe` kept showing `AXTabBar=absent` and one `AXWindow`), so
there was no tab to detach. `orca computer`'s `ok` is dispatch acceptance only,
exactly the caveat raised in review — a programmatic click to guarantee focus
also failed (`ok: false`).

An earlier manual attempt *did* detach successfully and is recorded as a
preliminary observation, not an accepted result. Per the coordinator's stated
detach semantics, the correct expectations are **not** "zero neighbour movement"
or "unchanged column count": an additional independent frame is *expected* to
receive a new column, and layout movement caused by adding a real independent
window is expected. The right checks are: no duplicate/unavailable phantom, a
stable existing entity/column binding, and native frames agreeing with the
intended post-detach layout.

Observed in that preliminary attempt: the detached tab became a genuinely
distinct onscreen WindowServer surface (76494 onscreen alongside the retained
76499) and received a **new** column (49), while the original column (48) stayed
with the remaining surface; `rebound ... source=281v2 target=76499` assigned
continuity to the surface that stayed behind. That shape is consistent with the
expected detach semantics above, but I did **not** complete the required
phantom/binding checks, and two `created 76494` events appeared, so entity
binding on this path needs the same scrutiny. Left unverified rather than
asserted.

### Fullscreen round-trip: column ID changes; mechanism read from source

**Observed** (2 deterministic runs, wid 76341):

```
run 1: (1,43) -> enter -> (766,44) -> exit -> (1,45)
run 2: (1,52) -> enter -> (776,53) -> exit -> (1,54)
```

Entering fullscreen moves the window to the fullscreen Space; on exit it returns
to the user Space with a **different column ID**. The entity survives: one
`created 76341`, a single entity `261v2` throughout, zero retirement events.

**Mechanism (read in source, not inferred from logs).** This transition is not a
cross-surface handover and never goes through handover pairing, so my earlier
"settling-burst refusal" explanation was a misreading of a log line as the
mechanism. The code path is:

- Entry — `reconcile_native_fullscreen` (`src/ecs/workspace.rs` ~180-200) locates
  the source strip and index, calls `strip.remove(window)`, and stores
  `NativeFullscreenMarker { layout_strip, workspace_id, index }`. Removing the
  original member is **intended**: the interaction test
  `native_fullscreen_transition_removes_window_from_original_strip_without_focus_marker`
  (`src/tests/interaction.rs:503`) asserts *"fullscreen window must not leave a
  reserved column in the original strip"*.
- Exit/return — `move_fullscreen_window` (`src/ecs/workspace.rs` ~676) removes
  the window from all strips, then either `target_strip.insert_at(marker.index,
  entity)` or `append(entity)`. `LayoutStrip::insert_at` (`src/ecs/layout.rs:838`)
  **always allocates a fresh column**: it inserts `ColumnState::default()` and
  pushes/inserts a new `Column::Single`. The stored index restores the window's
  *position*, not the original column's identity.

So a changed column ID is the **expected consequence of the documented
entry/exit design**, which deliberately does not reserve the vacated column. It
is not evidence of layout-intent loss: ordinal and width intent are re-derived
for the new column by the normal path.

**What this does NOT establish.**

- No pre-fix regression claim is made. The reference baseline I once cited was
  snapshotted *after* the fix build and already contained the fix, so there is no
  valid pre/post comparison; `src/ecs/handover.rs` being untracked rules out a
  HEAD comparison too.
- Renaming this a "product failure" is **unsupported by the current contract**:
  the interaction test requires the vacated column to disappear, so keeping the
  original column ID across a fullscreen round-trip would contradict an existing
  assertion.
- **Untested:** custom set width surviving a round-trip, and stacked/tabbed
  columns surviving it (my fixtures were single-window single-column). Those are
  the cases where re-derivation *could* lose intent, and they were not exercised.

### Mission Control: unverified

`spool session mission-control` returns `status: accepted` but **no**
`MissionControlShow*` event reaches the daemon and no observable state changes
(space visibility unchanged, no AX expose elements). The system hotkey
(`Control+Up`) likewise produced no event and no MissionControlActive. Since the
scenario never engages, the no-op guard reports it unverified — a pass here would
have been vacuous.

## What is not claimed

- **The historic long residual on `3ef0ce05` remains causally unresolved.** It did
  not reproduce across the 10 accepted closes on this build (8 initial + 2
  passing replacements). That is a bounded negative result, not a demonstration
  that every delayed-close case is eliminated.
- Sampling still leaves gaps; between-sample state is unobserved and all timings
  are upper bounds.
- Single-instance results per cell; not a population estimate.
- **Detach is unverified** (could not establish a two-tab precondition, because
  `Cmd+T` reports dispatch acceptance while creating no tab in this
  environment). The one early manual detach observation is recorded as
  preliminary, not as a result.
- **Mission Control is unverified** — the command and the system hotkey both
  accepted without engaging it, so no interruption could be tested.
- **Fullscreen round-trips change the column ID** while preserving the entity.
  The mechanism is read from source, so this is *consistent with the documented
  entry/exit contract* (the vacated column is deliberately not reserved), but it
  is **not proven benign**: custom set width and stacked/tabbed columns surviving
  a round-trip are **unverified**. No pre-fix regression claim is made, and the
  identity rule was not touched.
- `orca computer` hotkey `"ok": true` means *dispatch acceptance only*. This bit
  me twice (a tab that was never created, and a close whose confirmation was
  false while the close itself succeeded). Any future scenario must verify the
  native effect, never the acknowledgement.

## Fixture provenance and cleanup

Every fixture was created by this worker as a fresh isolated Ghostty via
`open -na` with its own `--config-file` and `XDG_CONFIG_HOME`
(`window-save-state = never`), and each was killed at the end of its cell.

- Fixtures: every fixture was a fresh isolated Ghostty (`open -na`, its own
  `--config-file` and `XDG_CONFIG_HOME`, `window-save-state = never`) and each was
  terminated at the end of its cell. An exact instance count is deliberately
  **not** asserted here: the `cfg-*` directory set under
  `/tmp/spool-omp-followup/` includes fixtures from the earlier *voided*
  exploratory matrix (which used 3 cells per scenario before the corrected
  2-per-scenario run), so directory count is not a faithful fixture count.
  Only the **11 sampled runs** and **10 accepted cells** above are evidence-based
  numbers.
- One orphaned window (76206) from the `LAUNCH_FAILED` cell was closed with the
  targeted AX close helper (`axclose`, matched by AX title) — never a blanket
  process kill.
- **Operator windows were never targeted.** The user's Finder `71334`
  (`home-cortex`) was verified intact at the end, and the operator's four
  Ghostty processes were untouched.
- Verified end state: **7 columns** in Space 1 (operator windows only), no
  `cfg-*` fixture processes remain, fullscreen Spaces empty.

## Files changed

**No `src/` change was made this session** (verified: no `src/**/*.rs` mtime
within the session window), so no `cargo fmt` / `cargo test --workspace` /
`cargo clippy` run was required or performed. The dirty tree and unrelated
`shared_types` changes were left untouched.

All files below are **untracked working-tree additions**, not committed:

- `docs/reviews/native-tab-omp-followup-2026-09-20.md` — this report
- `docs/reviews/evidence/native-tabs-omp-followup-2026-09-20/`:
  - drivers/probes: `probe.py`, `close_once.py`, `scenario.py`, `matrix.py`,
    `run_edges.py`, `edges.py`, `menuitem.c`
  - analysers: `column_identity.py`, `column_disposal.py`, `close_verdict.py`
    (offline close verdict, delegated to by the driver), `correlate.py`,
    `neighbours_omp.py`
  - per-run data: `close-*.jsonl.gz`, `*.result.json`, `*.correlation.json`,
    `*.edge.json`, `matrix-results.json`, `rerun-results.json`,
    `edge-results.json`
  - negative/positive controls: `POSCTL-*.jsonl.gz`, `CTL-*.jsonl.gz`
    (unknown / lingering-column / relocation / offscreen-only),
    `FCTL-*.jsonl.gz` (neighbour late-tail motion / unreadable)
  - **`daemon-evidence-lines.txt`** — the durable daemon-log excerpt with the
    exact matched WID/PID/timestamp lines behind every accepted close (not just
    a `/tmp` reference)

## Reproducing

```sh
# a single asserted close (exits 2 INVALID unless the exact fixture is live)
python3 docs/reviews/evidence/native-tabs-omp-followup-2026-09-20/close_once.py \
        <pid> <wid> /tmp/out.jsonl label
# native-evidence correlation for that run
python3 docs/reviews/evidence/native-tabs-omp-followup-2026-09-20/correlate.py \
        <daemon.log> <wid> /tmp/out.jsonl
```

Analysers carry nonzero failure exits: INVALID = 2, FAIL = 4, sampler problems = 6.
