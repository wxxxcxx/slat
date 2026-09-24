# Native-tab handover acceptance — supplemental concurrent/whole-desktop run

> **Historical failure record — superseded for the tested scenarios.** The verdict below belongs to this report's binary and capture. Subsequent fixes and [final presentation acceptance](native-tab-presentation-acceptance-2026-09-20.md) cover Finder/Ghostty switching and close behavior. Preserve the failure evidence; do not treat it as the current candidate's verdict. See the final report for untested boundaries.

Date: 2026-09-20. Supplements (does not replace or edit)
[the acceptance record](native-tab-handover-only-acceptance-2026-09-20.md), which
has since received explicit audit corrections. This run closes two coverage gaps in that record and reports
a **Finder defect the earlier run could not see**.

Companion artifact for the fix: the raw timestamped trace is in
[evidence → finder-selected-close-trace.md](evidence/native-tabs-2026-09-20-handover/finder-selected-close-trace.md).

> **This run supersedes the broad Finder acceptance conclusion.** The archived
> earlier runs included ineffective shortcuts as well as real surface changes;
> they do not justify attributing every earlier pass to ineffective input. The
> new, captured selected-close sequence reproducibly replaces the column. This
> concrete failure takes precedence over the earlier scoped passes.

## What was wrong with the earlier evidence

1. **Neighbour claims were unproven.** `observe.py` collected CoreGraphics rows
   only for the fixture's pid, so `neighbours.py` could not observe any other
   application. Its earlier "0 neighbour motion" was vacuous.
2. **Cadence was overstated.** Samples were taken only *after* each hotkey call
   returned, with the sampler and the action in one thread. Measured
   inter-sample gap at that time was 255–311 ms, not the ~120 ms implied, and no
   sample existed *during* an action.

Both are addressed by the updated repo harness (`cg_scope="desktop"`,
whole-desktop CG with `owner`/`name` stripped) and by running the sampler as a
**separate OS process** (`sampler_proc.py`) so it cannot be starved by the
action thread's subprocesses.

## Harness state used

- Repo scripts imported afresh from
  `docs/reviews/evidence/native-tabs-2026-09-20-handover/`. No monkeypatch was
  applied: an earlier `_tolerant_sh` override I had added was **removed** once
  repo `spool_json` handled the exit-3/`status=="partial"` case structurally.
- Daemon PID 72386, binary inode 99630432 = on-disk debug build
  (`4f0642b8…a070ca`). Its stdout/stderr are `/dev/ttys007` (a private PTY from
  the process manager), read through `hub logs`; they are not a file and not in
  the Orca terminal inventory.
- Fixtures: dedicated Ghostty (own `--config-file`, `window-save-state = never`,
  PID 69799, column 12) and a dedicated Finder window (column 13). The operator's
  windows were never closed.

## Measured cadence (actual, not nominal)

| Run | samples | gaps n | min | p50 | mean | p90 | max |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| g3 Ghostty | 121 | 120 | 0.103 | **0.116** | 0.137 | 0.195 | 0.343 s |
| f3 Finder | 96 | 95 | 0.097 | **0.115** | 0.133 | 0.159 | 0.462 s |
| frepro (minimal repro) | 90 | — | — | — | — | — | — |

Per-sample cost p50 0.115 s (whole-desktop CG, ~390–406 rows). Phase attribution
relative to each action: g3 before/during/after = 89/14/18, f3 = 62/15/19 — so
samples now exist **inside** action windows. `orca computer hotkey` latency is
0.12–0.53 s, so actions are not sampled instantaneously.

**Coverage limit, stated plainly:** nothing is claimed about state between
samples. The Finder column-id change below was caught inside the action window,
but a shorter-lived state could pass unseen at this cadence.

Whole-desktop coverage is real this time: every sample carries
`cg_scope="desktop"` and 389–406 native surface rows (g3) / 399–406 (f3).
`neighbours.py` exits 2 INCOMPLETE if handed the old pid-only evidence — verified
against `steps-g1-cycles.jsonl.gz`, which now reports `INCOMPLETE` rather than a
false pass.

## Partial collection issues (reported, not suppressed)

Every sample records `collection_issues`; all g3/f3 samples carry exactly one:
`window list` returned exit 3 / `status="partial"` because six projections are
`not_recorded` for two floating windows unrelated to the fixtures —
**46791** (Chrome) and **70657** (Orca), each `display_id`/`on_screen`/`space_id`.
g3 additionally shows transient `title` `not_recorded` for the fixture's own
successor surfaces 75481/75485/75489 while they were being adopted. These are
recorded per sample and do not affect layout or frame conclusions.

## Results

### Ghostty — clean

Own column 12, ordinal 4, width 926.0, unchanged across the whole run. **12
handovers, 0 frame changes** (`frames2.py` exit 0); every substitution
`out`/`in` frame identical at `(66, 38, 918, 1032)`.

`desktopdiff.py` shows only col 12's window id swapping
(`75366↔75473/75481/75485/75489/75493`); no column add/remove anywhere.

`neighbours.py`: **0 unexplained neighbour motion, exit 0** — this is the claim
that was unproven before and is now supported at desktop scope.

One `check3` P3 on g3: sample s0058 (during `close`) lists departing surface
75481 in column 12 as `available=false, visible=true` for a single sample while
the successor is already tracked. Identity/ordinal/width unchanged; self-resolves.

### Finder — defect reproduced

Own column **13 → 14 → 15** on the two selected-tab closes. This is the
historical defect class the earlier run reported as fixed; the earlier run
missed it because its Finder "switch" steps (`Cmd+1`/`Cmd+2`) were **inert**, so
the close always landed on a freshly selected tab in a way that happened to
avoid the race. Using a real switch (`Ctrl+Tab`) makes it deterministic.

- `check3.py 75371`: **40 failures — 39 P1, 1 P3.**
  - P1 begins at **s0057** (during `close_selected`, action 5) — owner
    `('1',13) → ('1',14)` — and persists for the remaining 39 samples, i.e. the
    relocation never recovers.
  - A second relocation at **s0076** (`close_selected2`) takes it to `('1',15)`.
  - P3 at s0038 (during `add`): departing 75499 listed `available=false`.
- `desktopdiff.py` isolates the damage precisely: at `s0056→s0057`
  `+col ('1',14) … -col ('1',13)` and at `s0075→s0076`
  `+col ('1',15) … -col ('1',14)`; every other column untouched.
- **Ordinal (5) and width (928.0) are preserved, and all 8 surface substitutions
  are frame-identical** (`(992, 38, 920, 1032)`). So this is an
  identity-allocation defect only — it is *not* the old width-reseed bug.
- `neighbours.py`: 0 unexplained neighbour motion, exit 0.

Root cause, established from the daemon trace (full slice in the companion file):
the departing surface is **retired as destroyed before the handover edge is
consumed**. `reconcile.rs:1475` (`AX and WindowServer inventories confirmed
missing window window_id=75505`) fires at `23:46:34.047329Z`; the
`SpaceHandover{left=75505,joined=75499,space_id=1}` halves arrive at
`23:46:34.071742Z`/`.071780Z`, **27.7 ms later**. By then
`endpoint(world, left)` is `None`, so `handover.rs:376` refuses
(`handover source is not tracked; refusing to infer continuity`) before
`validate()` is ever reached, and the successor is admitted as a new window in a
new column (`triggers.rs:2020`, `New window inserted at 4`). The same pair in the
opposite direction succeeds 2 s earlier because no retire had yet occurred.

This is destruction-before-edge — **not** missing pairing (the pair is emitted
and consumed) and **not** validation rejection.

### Operator's own windows

The operator's Finder window 71334 held column 7 / ordinal 2 / width 544 with
**zero variation** across both runs (single observed tuple). The operator's
Ghostty instance was not driven in this run.

## Verification commands

```
# cadence reflects real gaps, not the sleep argument
python3 - <<'EOF' … statistics over steps["kind"]=="gap" … EOF

# desktop-scope neighbour proof; exit 0 = checked, 2 = INCOMPLETE, 1 = findings
python3 neighbours.py g3-concurrent.samples.jsonl.gz   # exit 0
python3 neighbours.py f3-concurrent.samples.jsonl.gz    # exit 0
python3 neighbours.py steps-g1-cycles.jsonl.gz          # exit 2 INCOMPLETE (guard works)

python3 frames2.py 12 g3-concurrent.samples.jsonl.gz    # 12 handovers, 0 changes
python3 check3.py 75371 f3-concurrent.samples.jsonl.gz  # 39 P1 + 1 P3 -> exit 1
```

Analyzers take sample-only JSONL; the combined run files interleave
`gap`/`action` records, so run `split.py` first or use the committed
`*.samples.jsonl.gz`.

## Historical sample-count correction

Repo `steps*.jsonl.gz` total **1104** records, but
`steps-injected-bug.jsonl.gz` is the synthetic positive control (**101**
samples). Real historical samples are therefore **1003**. The earlier record
said 1104 without excluding the control; that figure was wrong.

## Artifacts added

- `g3-concurrent.samples.jsonl.gz` — Ghostty, desktop scope, concurrent sampler
- `f3-concurrent.samples.jsonl.gz` — Finder, desktop scope, concurrent sampler
- `frepro-finder-selected-close.samples.jsonl.gz` +
  `frepro-finder-selected-close.actions.jsonl` — minimal deterministic repro
- `finder-selected-close-trace.md` — timestamped destroy/retire trace + log source
- `conc2.py`, `sampler_proc.py`, `split.py`, `finder_repro.py`,
  `g3-concurrent.actions.jsonl`, `f3-concurrent.actions.jsonl`

Runtime source was not edited. The Finder fixture was left running as requested.

## Failing-binary record and frozen archive

All evidence in this record was produced by **one binary**, retained as the
before-state for the fix:

- sha256 `4f0642b880d12a53807feea5fcc17b7c083a431f3af02e2eeeda9ac3e9a070ca`
- inode `99630432`, daemon PID 72386

Frozen copy (compressed, integrity-checked) at
`/tmp/spool-acc2/archive-failing-4f0642b8/` with a `README.txt` carrying the
binary identity, the repro command, and the per-analyser results:

| File | Records |
| --- | ---: |
| `f3.jsonl.gz` (Finder combined) | 191 |
| `f3.samples.jsonl.gz` | 96 |
| `g3.jsonl.gz` (Ghostty combined) | 241 |
| `g3.samples.jsonl.gz` | 121 |
| `frepro.sampler.jsonl.gz` (minimal repro) | 179 |

Fixtures deliberately left alive at archive time: Finder PID 87963 window
75499 (Space 1 column 16), Ghostty PID 69799 window 75366 (column 12);
operator windows untouched. Fix verification awaits the rebuilt binary — no
further runs against this build were made after the archive.
