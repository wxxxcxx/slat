# Native-tab final acceptance — authoritative-teardown fix

Date: 2026-09-20. Bounded acceptance of the final build. Runtime source not
edited by the tester; identity rule untouched.

## Builds and truthful bookkeeping

Two builds were in play; results are reported against the build that actually
produced them.

| Build | Role | Tested here |
| --- | --- | --- |
| `1531bef3fda87e83508132bc60d2ca87288c22b549b3e394bf2b369d97f8f5e9` | behaviour-bearing final | **all test results below** |
| `7a3fdd81560ac40e7065c45ab2b83936b28baf33ada95f1cc9330966734d1108` | documentation-comment-only rebuild of `DestroySource::Reconciliation` | **not exercised** |

The `7a3f` rebuild changed **exactly two comment lines** on
`DestroySource::Reconciliation` (verified in source: the variant's doc comment is
a two-line block describing an inventory audit that confirmed disappearance or
definitive AX teardown for one tracked incarnation, with WindowServer possibly
still caching its surface). An earlier note here cited a `git diff` of 10
insertions / 2 deletions — that figure was the **cumulative working-tree diff
including earlier work**, not this rebuild, and was wrong. No runtime logic
differs, so `7a3f` is behaviour-identical to `1531bef3`. Per instruction, passed
scenarios were **not** redone for a comment only. Every result below is on
`1531bef3`.

- `1531bef3` daemon: PID 80340, inode `99700523` — running executable verified
  (`lsof` inode == on-disk inode at the time; hash matched the announced digest)
- `7a3f` daemon: **PID 3913**, inode `99701345` — left running as required;
  `lsof -p 3913 -a -d txt` inode `99701345` == on-disk inode, hash
  `7a3fdd81…d1108`; live `space list` query working (reported 8 windows on
  visible Space 1 at verification time, when my Finder fixture was still
  present; **7** after cleanup below)
- the temporary `[DEBUG-ghostty-retire]` tag is absent from the source

## Acceptance matrix (`1531bef3`)

| Scenario | Result |
| --- | --- |
| Finder minimal 4-handover loop | **PASS** — 4 handovers, 0 frame changes, owner column 5 stable |
| Ghostty add / switch / selected-close | **PASS** — 12 handovers, 0 frame changes, owner column 9 stable |
| Ordinary last-window close (asserted baseline) | **PASS** — AX 0 immediately after; row + column removed in **0.668 s** |
| Whole-desktop neighbours (both) | 0 unexplained motion, exit 0 |

### Finder — minimal 4-handover loop

Same preserved repro (`finder_repro.py`: `Cmd+T` → `Ctrl+Shift+Tab` →
`Ctrl+Tab` → `Cmd+W`), fixture 75517, owner column 5:

```
s0014 75517->75792 out=(1000,38,912,1032) in=(1000,38,912,1032) SAME
s0019 75792->75517 SAME
s0034 75517->75792 SAME
s0049 75792->75517 SAME
4 handover(s), 0 frame change(s)
check3.py 75517 -> PASS (exit 0); neighbours -> 0 motion (exit 0)
```

Column 5 / ordinal 5 / width 920.0 held throughout; no column add/remove. This
is the same sequence that produced 40 failures (39 P1, 1 P3) on the pre-fix
build and relocated the owner `13 → 14 → 15`.

### Ghostty — add / switch / selected-close

`conc2.py ghostty` on fresh isolated fixture PID 83462 (window 75800, column 9),
13/13 actions accepted:

- 12 handovers, all frame-identical at `(1010, 38, 902, 1032)`
- `check3.py 75800` **PASS**, exit 0 — note the earlier `P3 s0033`
  departing-surface availability blip did **not** recur in this run
- owner column 9 / ordinal 6 / width 910.0 stable; 0 neighbour motion

### Ordinary last-window close — with required baseline assertion

The operator correctly rejected an earlier soft run: `close_measure.py` only
printed its baseline, so a window already gone before the action could be scored
as a pass. The script now **requires** both conditions and aborts non-zero
otherwise:

```
BASELINE spool_present=True ax_windows=1 owner_column=[('1', 11, 6, 910.0, [75842])]
close ok=True sent ... (0.221s)
  AX windows immediately after: 0
ROW REMOVED at sample 1 delay=0.668s
  columns then: [1:[74441], 2:[73451], 3:[70683], 4:[71334], 5:[75517],
                 6:[143], 7:[60889], 8:[73414]]     # column 11 [75842] gone
PASS: row removed after 0.668s
```

Fresh fixture PID 98035 / window 75842, verified live (row present, AX = 1)
immediately before the single `Cmd+Shift+W`. Log confirms the authoritative
sequence:

```
00:17:01.456530Z notify.rs:397 WindowClosed window_id = 75842
00:17:01.456634Z notify.rs:385 SpaceWindowDestroyed space = 1, window_id = 75842
00:17:01.485975Z reconcile.rs:1479 AX and WindowServer inventories confirmed missing window window_id=75842 pid=98035
```

So on a live fixture the ordinary close completed in well under a second with
**no residual column and no phantom** — the behaviour that the earlier
`3ef0ce05` run showed lagging by seconds-to-minutes.

### Invalid / no-op runs, preserved not hidden

- `INVALID-window-close-preclosed.samples.jsonl.gz` — the run the operator
  flagged. Verified from the file itself: the fixture id 75800 is **absent in
  every sample including the pre-roll** (`pre-present any: False`), so its
  "FIRST ABSENT" value is meaningless and is **not** counted as a delay or a
  pass. A preceding aborted invocation had already sent the close.
- `final-window-close-softscript.samples.jsonl.gz` — the soft-script run that
  *was* on a genuinely live fixture (row present through `t0`, AX = 1, close
  accepted, row removed at 0.691 s). Retained for the record, but the hardened
  asserted run above is the acceptance.

## Limits — what is not claimed

- **The earlier long-lag root cause is not resolved.** The two `3ef0ce05`
  fixtures (75366, 75671) were retained for seconds-to-minutes before disposal;
  the final build did not reproduce that on its two valid closes measured
  here (0.668 s and 0.691 s). The ~0.45 s diagnostic observation was on
  the separate `685a0f83` instrumentation build. Whether `1531bef3`
  fixes the delay, or the earlier lag was a different condition, is **not
  established** — no side-by-side A/B was run, and no tagged role result exists
  for those two windows because the instrumentation only existed in the
  intermediate diagnostic build.
- Single observed instance per scenario; this is not a population estimate.
- Sampling bounds remain as previously reported (~0.1 s order); nothing is
  claimed about state between samples.
- Per-sample partial-collection issues (six `not_recorded` projections for
  unrelated floating windows 46791/Orca 70657) continue to be recorded, not
  suppressed.

## Cleanup and preserved state

Cleaned, only my own fixtures, all created by the tester with isolated configs:

- Ghostty fixtures: PIDs 69799, 61673, 73267, 83462, 93313, 98035 (all launched
  with their own `--config-file`)
- **Finder fixture window 75517** — closed via its own `AXCloseButton`
  (`axclose`, matched by AXTitle) so no other window could be affected.

**Finder fixture identity, from the explicit creation record.** I created this
fixture on 2026-09-20 as a new Finder window on the temporary directory
`/tmp/spool-acc2/finderdir`. Its first surface was window **75371** (AX title
`finderdir`, evidence `f3-concurrent.samples.jsonl.gz` s0000). At that baseline
the only other Finder window was the operator's **71334** (`home-cortex`, its own
separate window, preserved throughout). The recorded successive tab surfaces of
that same created window are **75499 → 75503 → 75517 → 75521**, appearing during
my own `Cmd+T` steps in the same tracked chain (first appearance of 75517 is
`s0011` of `fixed-f3`, immediately after 75499 at `s0010`). 75517's AX title is
`W` because the new test tab opened the Home folder; a test tab opening Home does
**not** make it an operator window.

Cleanup result, verified: Space 1 now holds **7 columns**, fixture 75517 is gone,
and the operator's **71334** is intact (`available: true`, `on_screen: true`,
column 4). Earlier drafts of this report said "8 operator-only columns" while
still listing 75517 as a fixture — that was self-contradictory and is corrected
here.

Preserved: daemon **PID 3913 on `7a3f`** (verified inode 99701345 == on-disk, live
`space list` query working). Operator windows and the operator's four Ghostty
processes untouched; my Ghostty fixtures all gone.

## Artifacts

- `final-frepro-selected-close.samples.jsonl.gz` — Finder 4-handover loop, PASS
- `final-g3.samples.jsonl.gz` — Ghostty add/switch/selected-close, PASS
- `final-window-close.samples.jsonl.gz` — ordinary close, asserted baseline, PASS
- `INVALID-window-close-preclosed.samples.jsonl.gz` — preserved invalid run
- `final-window-close-softscript.samples.jsonl.gz` — soft-script run, retained
- `close_measure.py` — hardened driver with mandatory baseline assertion
- `axclose.c` — AX helper that closes only the window matching a given AX title
  via its own `AXCloseButton`; used to retire the Finder fixture without
  touching any other window
- pre-fix and intermediate sets retained unchanged: the archived
  `*-concurrent.samples.jsonl.gz`, `fixed-*.samples.jsonl.gz`, and
  `/tmp/spool-acc2/archive-failing-4f0642b8/`
- `/tmp/spool-acc3/ghostty-root-validity.md` — the `-25202` root-validity result
