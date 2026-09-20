# Native-tab presentation continuity — live acceptance harness (PREPARED, NOT RUN)

Date: 2026-09-20. Dispatch `ctx_04e69e2bb8eb`, task `task_8698951177e3`.
Status: **preparation only.** Nothing was executed against the desktop beyond
read-only self-tests; no fixture was created, no daemon restarted, no source
edited.

Plan under test: [native-tab-presentation-plan-2026-09-20.md](../../native-tab-presentation-plan-2026-09-20.md).
Diagnosis this harness must falsify: [check_border_trace.py](../native-tab-presentation-diagnosis-2026-09-20/check_border_trace.py).

## What exists

| File | Role |
|---|---|
| `sampler.py` | read-only wrapper; 244 lines (227 code); 3 subcommands (`run`, `mark`, `gaps`) |
| `README.md` | this file: exact root commands, per-case sequences, what is untested |

`sampler.py` mutates nothing: no writes to Spool state, no input injection, no
focus/move/close, no daemon restart, no GUI. Root performs every action.

Logging/trace limits and the display-id question root must resolve:
[coordinator-to-root-request.md](coordinator-to-root-request.md).

## Channels

| Channel | What it holds | Clock |
|---|---|---|
| `runs/<id>/samples.jsonl` | native probe: CG geometry/alpha/layer/onscreen + AX geometry per tracked window, plus system-wide focus | sampler monotonic (`t`), sample index `n` |
| `runs/<id>/poll.jsonl` | `session inspect`, `window list`, `space list`, per-Space `layout inspect`, per-wid `window inspect` | wall epoch |
| `runs/<id>/log.jsonl` | daemon log lines matching the trace namespace, read from the run's start offset | wall epoch (inside the line) |
| `runs/<id>/markers.txt` | root's action boundaries | wall epoch, plus re-emitted in-stream by the probe |
| `runs/<id>/manifest.json` | targets, probe path, log path, probe exit code, channel counts | — |
| `runs/<id>/gaps.json` | sampling rate, max/median gap, gaps > 50 ms, channel counts | — |
| `runs/<id>/actions.jsonl` | each `mark` as appended by root | wall epoch |

**Phase alignment.** `mark` appends `name|wall_epoch` to `markers.txt`; the probe
tails that file and emits `{"kind":"marker","name":"name|epoch","n":…,"t":…}`
IN-STREAM. Native phases are therefore exact by sample index; poll and log
phases align by wall clock.

**Absence rule.** Only a successful read can report absence. A failed read, an
unparseable document, or an unbound AX element is `parse_ok:false` / `UNKNOWN`.
A partial CLI document (rc 3) is a normal answer and is kept with its per-leaf
`issues`. `gaps` counts read failures instead of inferring missing windows.
The native probe applies the same rule: `present:false` only when the
WindowServer list itself was read; otherwise `bounds_ok:false`.

## Exact commands (root)

### 0. Preflight (read-only, no desktop change)

```sh
H=docs/reviews/evidence/native-tab-presentation-acceptance-2026-09-20
P=docs/reviews/evidence/hidden-space-layout-acceptance-2026-09-20/hiddenobs
D=$(pgrep -f "spool service run")

$P trust            # must print {"ax_trusted":true}
$P cglist $D        # Bar is layer 25 full-width; overlay is layer 8
```

Harness self-check (read-only, no GUI action) — verifies the wrapper end to end
against the daemon's own surfaces:

```sh
python3 $H/sampler.py run --seconds 3 --hz 120 --poll-hz 4 \
      --target bar:$D:<bar_wid>        # first output line prints the run dir
# take R from that line, then, while it is still sampling:
python3 $H/sampler.py mark selfcheck_start --run $R
python3 $H/sampler.py mark selfcheck_end --run $R
# after the run settles it prints gaps.json:
#   expect ~350 samples, median gap ~8 ms, markers_in_stream listing selfcheck_*
```

`<bar_wid>`/`<overlay_wid>` come from `$P cglist $D`.

**Target specs are `label:pid:wid[:follow]`.** `sampler.py` always appends
`:follow`, so an absent tracked window triggers a rediscovery of that pid's
frontmost on-screen layer-0 surface, reported separately as
`observed_native_id` — it is never substituted for the tracked identity. Root's
own capture ran the probe with `follow:false`; both are valid, but a reviewer
must know which was used, because it changes whether `cg:null` is accompanied by
a discovered id.

### 1. Owned Finder fixture (exact ids, never all Finder windows)

Root launches and acts. The fixture's ownership is proven by its private
`XDG_CONFIG_HOME` appearing in its own `ps eww`; `sampler.py` never decides this.

```sh
# a. inventory BEFORE (root's own diff basis)
python3 $H/sampler.py run --seconds 1 --target none >/dev/null 2>&1 || true
osascript -e 'tell application "Finder" to make new Finder window'   # ROOT action
# b. capture the fixture's exact CG window id via the probe, and keep the
#    BEFORE/AFTER CG lists yourself; id = the one that did not exist before.
$P cglist $(pgrep -x Finder)   # run once before and once after the launch
```

Only the id appearing in the after-minus-before difference is owned. Never close
or target any other Finder window; other Finder windows may share the same
window id range and the same pid.

### 2. Ghostty isolated instance

```sh
CFG=/tmp/spool-presentation-ghostty-cfg
mkdir -p $CFG
printf 'window-save-state = never\nwindow-new-tab-position = current\nconfirm-close-surface = false\n' > $CFG/config
XDG_CONFIG_HOME=$CFG open -na Ghostty.app --args --config-file=$CFG/config
# ownership proof: the private config path must appear in the process's own env
pgrep -fl ghostty | awk '{print $1}' | while read pid; do
  ps eww -o command -p $pid | grep -q "$CFG" && echo "owned pid=$pid"
done
```

Take that pid and its layer-0 surface wid from `$P cglist <pid>`.

### 3. Recording (screen read only)

`screencapture` supports `-v -V<seconds> -D<display>`; ffmpeg is available if a
longer or differently-paced capture is wanted. Both are reads of the screen.

```sh
screencapture -v -V120 -D1 runs/<id>/recording.mp4   # run alongside sampler.py
```

Screen recording is an additional witness, not the primary evidence; sampling
gaps are measured and reported regardless.

### 4. Ordinary switch

```sh
$P trust  # once, read-only
R=...   # from the run command below
python3 $H/sampler.py run --seconds 60 --hz 120 --poll-hz 4 \
  --target ghostty:<ghostty_pid>:<ghostty_wid> \
  --target bar:$(pgrep -f "spool service run"):<bar_wid> \
  --target overlay:$(pgrep -f "spool service run"):<overlay_wid> &
sleep 2
python3 $H/sampler.py mark baseline --run $R
orca computer hotkey --app pid:<ghostty_pid> --key Control+Tab --json --no-screenshot
python3 $H/sampler.py mark ordinary_switch_start --run $R
# ROOT presses the switch key here (Ctrl+Tab / Ctrl+Shift+Tab for Finder)
python3 $H/sampler.py mark ordinary_switch_end --run $R
sleep 2
python3 $H/sampler.py mark settle --run $R
wait
python3 $H/sampler.py gaps --run $R
```

### 5. Rapid switch

Same shape, `--seconds 60`, with switch keys issued back to back and no settle
between them. Mark a single `rapid_switch_start` / `rapid_switch_end` pair
around the burst so the whole burst is one phase; the sample index range shows
whether any gap hides a transition.

### 6. Selected close / last close

```sh
python3 $H/sampler.py mark selectedclose_start --run $R
# ROOT closes the SELECTED tab of the owned fixture, then:
python3 $H/sampler.py mark selectedclose_end --run $R
sleep 2
python3 $H/sampler.py mark selectedclose_settle --run $R

python3 $H/sampler.py mark lastclose_start --run $R
# ROOT closes the LAST tab (window withdrawal), then:
python3 $H/sampler.py mark lastclose_end --run $R
```

Never close a window that is not in the before/after ownership difference.

## Verdicts stay with root

`sampler.py` deliberately has no analysis or verdict code. Read `samples.jsonl`,
`poll.jsonl`, `log.jsonl` and `gaps.json` directly.

The known-format border-gap check remains
[check_border_trace.py](../native-tab-presentation-diagnosis-2026-09-20/check_border_trace.py);
keep its verdict separate from raw capture. Note it returns **1 when it finds
discontinuities and 2 when it finds none** — both non-zero — and it writes an
`overlay-trace-<ids>.log` file next to itself, so run it in a scratch directory
or delete that artifact afterwards. It matches the pre-fix
`frames=[(1, Some(<wid>), Some(CGRect …))]` line format only; if the
implementation changes that format it will report `NO_MATCH` regardless of
product behavior, which is not a pass.

Requested Bar/overlay trace fields are in
[coordinator-to-root-request.md](coordinator-to-root-request.md).

## What is ready vs untested

**Verified by read-only self-test on 2026-09-20** (daemon pid 26935, binary
sha256 `0540b3047d43…fb064`, mapped inode == disk inode):

- `sampler.py run` starts the probe and both channels, and writes all four files.
- Native sampling at 120 Hz: 674–992 samples per 6–10 s run; median gap 8.3 ms,
  max observed gap 52–82 ms, gaps > 50 ms counted per run.
- Markers are re-emitted in-stream with the sample index and sampler clock;
  `gaps` reports them (e.g. `n:343 t:2.928` for a mark taken 3 s in).
- `poll.jsonl` parses every call including `session inspect` rc 3/`partial`
  documents; zero read failures across the self-tests.
- `log.jsonl` tails from the run offset and matches `spool::focus_diagnostics`.
- Refusals: no probe, no targets, > 4 targets, malformed `--target` all exit 2.

**Not tested — root must confirm before trusting output:**

- The `spool::presentation_diagnostics` namespace does not exist yet (0 matched
  lines). `log.jsonl` will contain only `focus_diagnostics` until the
  implementation worker lands the gated trace. Absent lines mean *not emitted*,
  never "no event".
- No fixture was ever launched by this harness, so the Ghostty/Finder command
  sequences above are unexercised; the ownership-proof commands are the same
  shape as the prior accepted run but not re-run here. Root's own live capture
  in `coordinator/ghostty-before/` (22 s, 2641 samples at 120 Hz, plus
  `screen.mov`) used root's scripts and the probe directly, not this wrapper.
- **Inactive Ghostty tabs do not AX-bind.** Root's run shows the probe reporting
  `ax_unbound:true` for the inactive tab: Ghostty exposes 3 native surfaces for
  the window but only 2 AX windows, so the inactive tab's AX element cannot be
  resolved. CG geometry remains valid for that target (`present:true`,
  `bounds_ok:true`), but its AX read is UNKNOWN — do not read it as "the app
  reports no geometry". Focus continuity must come from the system-wide AX read
  in `sys`, not from the per-target AX block, for any inactive surface.
- Per-icon Bar rect/key/opacity and overlay decisions are not recoverable from
  native reads (Bar and overlay are single daemon-owned CG windows). They need
  root's requested trace fields.
- Screen recording was not started by this preparation (no GUI action taken);
  root has since produced one successfully with `screencapture -v`.
- A transient entirely inside a sampling gap is not excluded by design; gaps are
  measured, not hidden.

## Non-goals observed

No runtime source edit, no daemon build or restart, no GUI/input mutation, no
fixture creation, no subagent use, no probe rebuild (the existing read-only
`hiddenobs` is parameterized by path), no stale fixed WIDs or columns, no
copying of prior harness structure beyond the marker protocol and absence rule.

## Coordinator review corrections

Before desktop acceptance, the coordinator removed the incompatible hfsample fallback, required exact fixed target IDs (no automatic follow to another Finder window), preserved incomplete log lines, and made probe failure/zero samples fail the wrapper. Earlier preparation runs are not runtime acceptance. The actual before/after scenarios and verdicts are in `coordinator/`; native read failures remain unknown.
