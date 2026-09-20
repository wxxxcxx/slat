# Native-tab fix verification — fixed build vs Finder selected-close defect

Date: 2026-09-20. Verifies the bounded final-retirement fix against the defect
recorded in
[the concurrent/whole-desktop run](native-tab-concurrent-desktop-verification-2026-09-20.md)
and traced in
[the selected-close trace](evidence/native-tabs-2026-09-20-handover/finder-selected-close-trace.md).
Runtime source was not edited; the identity rule was not touched.

## Build under test

- sha256 `3ef0ce059310b9dc4274d1611811f6f9d9faa2b47550275552ed17ff35341eeb`
- inode `99693248`; daemon PID **25216**, restarted from
  `target/debug/spool` in this worktree
- **the running executable was verified to be the rebuilt file**, not the
  previous build: `lsof -p 25216 -a -d txt` inode `99693248` == on-disk inode,
  and the on-disk hash matches the announced digest. The pre-fix daemon (PID
  72386) held the superseded inode `99630432`, which is the archived
  `archive-failing-4f0642b8/` evidence set.
- Fix as described by the operator: both AX and audit final disposal queued for
  the same existing 100 ms intake grace, entity/incarnation bound, no renewal,
  real paired Space event still the sole continuity criterion.

> **Note added after testing.** All results below were produced by the daemon
> running inode `99693248` / sha256 `3ef0ce05…41eeb` throughout (started
> 07:54:09, tests 07:54–08:04). While this report was being written, a **newer**
> build appeared on disk: sha256
> `685a0f83ee6667e1cce645cacfdfe1ae5d90f5cbb3c44e6c8b9dc1a641520324`, mtime
> 08:05:34. That binary is **not** verified by this record, and the daemon was
> deliberately not restarted onto it. Re-run the commands below against it if
> it is intended to supersede `3ef0ce05`.

## Result summary

| Run | Pre-fix | Fixed |
| --- | --- | --- |
| Finder minimal repro (`finder_repro.py`) | 40 failures (39 P1, 1 P3) | **PASS**, exit 0 |
| Finder full sequence (`conc2.py finder`) | 39 P1 persistent relocation | **PASS**, exit 0 |
| Ghostty full sequence (`conc2.py ghostty`) | 12 handovers, 0 frame changes | 12 handovers, 0 frame changes; 1 P3 |
| Whole-desktop neighbours (both) | 0 motion | 0 motion, exit 0 |
| Frame preservation | exact | exact |

### Finder: the reported defect is fixed

Preserved minimal repro (`Cmd+T` → `Ctrl+Shift+Tab` → `Ctrl+Tab` → `Cmd+W`),
same fixture 75499, same column:

- Fixture owner column **5 held for the entire run**; ordinal 5 and width
  `928.0` unchanged. Pre-fix this same sequence relocated the owner
  `13 → 14 → 15`.
- 4 handovers, all frame-identical at `(992, 38, 920, 1032)`.
- `desktopdiff.py` shows only the fixture column's window id swapping
  `75499 ↔ 75513`; **zero `+col`/`-col` lines**. Pre-fix there were two
  column add/remove pairs at exactly the two close steps.

Full Finder sequence (`add`, `switch_next`, `switch_prev`, `add2`,
`switch_next2`, `close_selected`, `switch_next3`, `close_selected2`):

- 8 handovers, 0 frame changes, owner column 5 with ordinal 5 / width 928.0
  throughout; again no column add/remove anywhere.
- `check3.py` PASS; `neighbours.py` 0 unexplained neighbour motion (exit 0).

Daemon log confirms the causal fix directly. All four repro handovers share the
**original entity**:

```
00:0x: rebound native target from Space handover without editing layout source=205v0 target=75513
00:0x: rebound ... source=205v0 target=75499
00:0x: rebound ... source=205v0 target=75513
00:0x: rebound ... source=205v0 target=75499
```

Pre-fix, the close that followed a real switch produced a *new* entity
(`source=270v1 target=75505` succeeded, then `263v1` was admitted fresh) and
`handover source is not tracked; refusing to infer continuity`. That refusal is
now absent, and no `handover source is not tracked` warning appears in the
fixed run.

### Ghostty: unchanged, one transient observation

12 handovers, 0 frame changes, owner column 1 / ordinal 1 / width 926.0 stable,
0 neighbour motion. One `check3` finding — **P3 s0033**: during
`close_selected`, column 1 listed the departing surface 75524 as
`available=false` for one sample while the successor 75366 was already tracked;
it resolved in the next sample.

Preserved as an observation, per the operator: this is a **non-atomic query /
transient** artifact. A follow-up probe recorded each sub-query's own start/end
(`skew_drive.py`, 246 rounds spanning three add/close cycles) and found **0
rounds** with an unavailable column window, so the P3 was not reproduced in that
sample. That is **not** proof that transients are absent — it is a bound on how
often this cadence catches one. No claim of unconditional availability is made.

## Second finding: normal whole-window close is delayed, not stranded

Tested because the fix stages final disposal. A normal close
(`Cmd+Shift+W`, i.e. close the window, not a tab) is **not** a handover and has
no paired Space event, so the staged retirement is expected to release.

Observed on two independent fixtures (PID 69799/window 75366 and
PID 61673/window 75671, both isolated configs):

- immediately after the close: app **AX windows: 0**, native surface still
  present (`onscreen=false`), and Spool still held the window in its column as
  `available:false` — for **at least 8.6 s** across 33 dense samples (75366),
  and still at capture for 75671.
- while retained, the closed window occupied a strip slot: other Space-1
  windows were pushed right (several settled at `x=1911`, off a 1920-wide
  display) until disposal completed.
- **both were eventually disposed and both columns disappeared** (75366 gone by
  ~2.8 min after its close; 75671 gone within ~45 s), after which the layout and
  frames were correct again.

Pre-fix, the same action removed its column within the first dense sample
(~0.12 s): `steps-g1-cleanup.jsonl.gz`, `cleanup-pre-02 → cleanup-closewindow-00`
removes column 9. Measured retention on the fixed build is
**seconds-to-minutes**, which is a behaviour change on the normal close path and
is called out for the operator rather than treated as a pass.

Decisive log facts for 75671 — the AX destroy observer was registered and then
**never observed to fire or be removed**, and no Space destroy was seen:

```
00:03:34.859110Z DEBUG spawn_window_trigger:ax_observer_registration app.rs:766:
  adding AXUIElementDestroyed AXUIWrapper 0xabb89a580 pid=61673
  which=Window(75671, 1668306680) element=AXUIWrapper observer=0xabb89a580
```

Absent for 75671 over the retained log: `SpaceWindowDestroyed space = 1,
window_id = 75671`; any `AXUIElementDestroyed` callback / `window_destroyed_trigger`;
`removing AXUIElementDestroyed ... target=75671`; `WindowClosed`/`804`. In the
same daemon `SpaceWindowDestroyed` is abundant for other windows, so the absence
is a real signalling gap, not a logging filter. Full slice, log source
(`/dev/ttys007` PTY read via `hub logs`), and repro:
[evidence → ghostty-window-close-trace.md](evidence/native-tabs-2026-09-20-handover/ghostty-window-close-trace.md).

This is consistent with a missing teardown observation/lifecycle rather than a
deferred-retirement leak (`release_retirements` drops an entry once
entity/id/incarnation stop matching). Root cause of the eventual release (late
SLS/AX teardown vs a periodic reconcile sweep) is **not established**.

## Cadence and method

Same method as the previous run: separate-process whole-desktop sampler
(`sampler_proc.py`), repo `observe.py` imported fresh (no monkeypatch), gzip and
failure-exit codes honoured. Partial-collection issues are recorded per sample:
every sample carries one `window list` `status="partial"` entry with six
`not_recorded` projections for unrelated floating windows (Chrome 46791, Orca
70657). Small-N cadence measured here: ~115 ms p50 per sample in the earlier
run; this run's files are archived with their own timestamps. Nothing is claimed
about state between samples.

## Verification commands

```
python3 check3.py 75499 fixed-frepro-selected-close.samples.jsonl.gz   # PASS
python3 check3.py 75499 fixed-f3.samples.jsonl.gz                      # PASS
python3 check3.py 75366 fixed-g3.samples.jsonl.gz                      # FAIL: P3 s0033 (transient)
python3 frames2.py  5    fixed-f3.samples.jsonl.gz                     # 8 handovers, 0 frame changes
python3 neighbours.py    fixed-f3.samples.jsonl.gz fixed-g3.samples.jsonl.gz  # 0 motion, exit 0
```

## Artifacts

- `fixed-frepro-selected-close.samples.jsonl.gz` — repro, PASS
- `fixed-f3.samples.jsonl.gz` — Finder full sequence, PASS
- `fixed-g3.samples.jsonl.gz` — Ghostty full sequence (P3 s0033)
- `fixed-ghostty-window-close.samples.jsonl.gz` — normal-close retention samples
- `ghostty-window-close-trace.md` — normal-close ordering, log source, repro
- prior failing set retained unchanged: `archive-failing-4f0642b8/` (in `/tmp`)
  and the committed pre-fix `*-concurrent.samples.jsonl.gz`

No process was quit; fixtures from both runs are preserved. Runtime and the
identity rule were not modified.
