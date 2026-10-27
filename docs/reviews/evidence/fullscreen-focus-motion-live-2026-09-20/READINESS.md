# Live verification preparation — focus + motion

Date: 2026-09-20
Dispatch: `ctx_db6350ee6779`, task `task_2fb5f4b1f5a6`
Status: **PREPARED** — no GUI action, no daemon restart, no runtime source edits.
Awaiting: root desktop-slot grant + approved built hash.

## Collector: `hfsample` (new, validated)

`axprobe` was unusable for this: it spawns per call and prints multi-line, giving
only ~27 Hz through a Python parent. `hfsample` polls in-process and emits one
JSON object per line, paced to a requested rate.

Measured, read-only, no GUI interaction:

| Probe | Rate | Per-sample |
|---|---|---|
| `axprobe` via subprocess | ~27 Hz | 37.1 ms median |
| `hfsample` paced 240 Hz | **206 Hz** | 4.16 ms median, 5.08 ms p95 |

Per-record fields:

| Field | Meaning |
|---|---|
| `n`, `t` | sample index, monotonic seconds taken *before* the read |
| `present`, `id` | tracked CG window id; `present:false` when absent (never a zero-size row) |
| `x`, `y`, `w`, `h` | native surface geometry from `CGWindowListCopyWindowInfo` |
| `onscreen`, `alpha`, `layer` | surface state |
| `sys_app_ok`, `sys_app_pid`, `sys_app_err` | systemwide focused application: read success, pid, raw AXError |
| `sys_win_ok`, `sys_cg_ok`, `sys_cg` | that application's focused window and its **native** CG id |
| `focus_ok` | whether the fixture-local AX focus read succeeded |
| `focused_ax`, `focused_cg` | the fixture's own focused window, and its native CG id |
| `focused_cg_ok` | whether the native id binding succeeded; `0` means UNKNOWN |
| `fx`, `fy`, `fw`, `fh` | the fixture-reported focused window geometry |

**Two focus scopes, because one is not enough.** Fixture-local
`AXFocusedWindow` is kept as extra evidence only: an inactive application keeps
reporting its own window, so it cannot establish global continuity. Measured
directly — sampling an **inactive** owned Ghostty (pid 22997) while another app
held focus:

```
fixture-local focused cg = 74441   (ok=1)   <- its own window, stale
SYSTEMWIDE focused app   = 88508
SYSTEMWIDE focused window= 70657   (ok=1)   <- the true global focus
```

Both scopes are emitted every sample; the report treats `sys_app_pid`/`sys_cg`
as the authority for global focus and never substitutes the local value.

**A collection pitfall found and fixed.** Systemwide AX returned
`-25204` (`kAXErrorCannotComplete`) on **100%** of samples when the per-sample CG
window-list read was skipped (`wid=0` at any rate: 2/10/60/240 Hz), and **0%**
when it ran. The CG read is therefore unconditional now — it keeps the AX
connection healthy and guarantees the tracked surface is never sampled without a
fresh WindowServer snapshot. This is why a systemwide read must never be assumed
to be "randomly flaky": the failure was systematic and is now eliminated.

**AX → CG binding is native, not geometric.** `focused_cg` comes from the
private `_AXUIElementGetWindow(AXUIElementRef, CGWindowID*)`, the same API the
existing probes use. Geometry is never used to infer which window is focused.
When the call fails, `focused_cg_ok:0` and the target is reported **UNKNOWN**.

Validated against a live application (Orca, pid 88508):

```
ax[0] err=0 cg=71490   ax[1] err=0 cg=78281
ax[2] err=0 cg=70661   ax[3] err=0 cg=70657
FOCUSED err=0 cg=70657
```

Every returned id is present in the CG window list for that pid, and the focused
id matches the layer-0 surface — a true native identity, not a geometry guess.

A missing read is emitted as missing (`present:false`, `focus_ok:0`, or
`focused_cg_ok:0`) — never as "absent" and never smoothed over. Each record is
timestamped individually, so a late sample reads as a gap rather than implied
coverage.

## Driver: `fullscreen_roundtrip.py`

Hard-gated. `run`/`launch` refuse unless `OMP_DESKTOP_SLOT_HASH` is set to the
root-approved built sha256 *and* it matches the disk binary. Verified refusing:

```
$ env -u OMP_DESKTOP_SLOT_HASH ./fullscreen_roundtrip.py launch
REFUSING: OMP_DESKTOP_SLOT_HASH is unset. Root must grant the desktop slot and
provide the approved built hash before any GUI action.   (exit 2)
```

Fixture ownership is proved by the private config argument
(`ps eww -p <pid>` contains `/tmp/spool-fslive/cfg/config`), plus a CG window-id
inventory diff — never by process name alone.

## Exact command sequence

```sh
# 0. gate
OMP_DESKTOP_SLOT_HASH=<approved-sha256> fullscreen_roundtrip.py binary
# 1. baseline operator inventory
spool window list --json > operator-inventory-before.json
# 2. launch fixture (own XDG_CONFIG_HOME)
XDG_CONFIG_HOME=/tmp/spool-fslive/cfg open -na Ghostty.app \
    --args --config-file=/tmp/spool-fslive/cfg/config
#    diff CG ids before/after -> owned WID + pid; ps eww proves config ownership
# 3. DIFFERENT source-Space focus history — with a SECOND OWNED fixture.
#    No user window is focused, moved or closed to create the history.
XDG_CONFIG_HOME=/tmp/spool-fslive/cfg-sibling open -na Ghostty.app \
    --args --config-file=/tmp/spool-fslive/cfg-sibling/config
spool window focus <sibling-owned-wid>
# 4. distinguishable restored start frame (not the ordinary target)
spool window grow width        # x3, real CLI, on the OWNED window only
# 5. high-frequency sampler (background)
hfsample <pid> <secs> <cg-wid> 240 > samples-entry.jsonl
# 6. entry
orca computer hotkey --app pid:<pid> --key Ctrl+Cmd+F --window-id <cg-wid>
spool space list --json          > space-entry.json
spool window inspect <wid> --json > inspect-entry.json
# 7. exit (same target)
orca computer hotkey --app pid:<pid> --key Ctrl+Cmd+F --window-id <cg-wid>
spool space list --json          > space-exit.json
# 8. daemon trace slice (see filter below)
# 9. close ONLY the owned fixture; re-record inventory; diff
spool window list --json > operator-inventory-after.json
```

## Daemon trace — a real blocker, stated up front

The running daemon (pid 92296) has **no `RUST_LOG`** in its environment, so it
emits at the default filter. The signals needed are:

| Signal | Target | Level |
|---|---|---|
| `presenting window frame` (presented-vs-desired per frame) | `spool::ecs::window_frame` | **TRACE** |
| `frame_commit` (write/readback + `write_us`) | `spool::focus_diagnostics` | DEBUG |
| `overlay_targets` (focus snapshot + marker) | `spool::focus_diagnostics` | DEBUG |
| `restoring the Space's previous focus` | `spool::ecs::workspace` | DEBUG |

So the daemon must be restarted with, minimally:

```
RUST_LOG=info,spool::focus_diagnostics=debug,spool::ecs::workspace=debug,spool::ecs::window_frame=trace
```

`spool::ecs::window_frame=trace` is the only source for per-frame
presented/desired values; without it, first-frame motion **cannot be attributed**
and the report must say so rather than claim "no flicker". This restart is a
desktop action and is included in the slot request.

## Sampling resolution — an ESTIMATE, not proof of coverage

Root is right to demote this: arithmetic is a planning estimate, not evidence.
Coverage is decided by the **actual gaps in the collected series** and by the
trace timing, and the analyser reports those directly (`interval_ms` median/p95/
max, plus explicit UNOBSERVED intervals for missing samples). The arithmetic
below is only used to show the intended rate is in the right order of magnitude.

Computed against the live configuration (`animation_speed = 32.0`,
`ANIMATE_SNAP_THRESHOLD = 5px`, `MAX_FRAME_ANIMATION_SECONDS = 1.0`):

| Quantity | Value |
|---|---|
| Sampler interval at 206 Hz | 4.85 ms |
| Motion exceeds the 5px snap threshold until | t = 127.9 ms |
| Samples captured during the moving phase | **≈ 26** |
| Distance covered by the first sample (300px travel) | **43.2 px** |
| Threshold that counts as "already at target" | 5 px |

So a first-write-to-final-target jump would appear as an ≈300px single-step
between consecutive samples — ~8.6px per ms against a 5px snap threshold, i.e.
unmistakable. The first captured step (43.2px) is also ~8.6× the snap threshold,
so a snap cannot hide inside the sampling interval at these distances.

Caveat to carry into the report: this holds for a **distinguishable** travel
distance. If the restored frame is already within the 5px snap threshold of the
layout target, `FrameTransition` snaps by design and there is no motion to
observe — that is correct behaviour, not a jump, and the run must use a start
frame deliberately moved away from the target (step 4 of the sequence).

Acceptance rests on the observed per-sample gaps and trace timestamps, not on
this arithmetic.

## Running-binary proof — a real defect this review caught

`lsof`'s `txt` entry for the daemon PID is the only proof of what is executing.
`stat` on the path is not: after a rebuild the path resolves to a new inode while
the process keeps the old one mapped, so comparing `stat(path)` with itself
always "matches".

That is not hypothetical here. Right now:

| Reading | Value |
|---|---|
| `lsof` mapped inode for pid 92296 | **99755845** |
| `stat` inode of `target/debug/spool` | **99763326** |
| running image == disk image | **false** |

So the daemon is running a **superseded build**; the current build's hash
`1dc54575…` is *not* what is executing, and the running image's hash is
**UNKNOWN** (its inode is no longer linked). `running_binary()` now reports
`running_matches_disk:false` / `running_sha256:null`, and the slot gate refuses
on a superseded build even when the granted hash matches the disk file. The
restart that the trace filter already requires must therefore be a restart onto
the **approved** build, and the run must record the post-restart `lsof` inode.

## Fixture hygiene

Every fixture in a run is **ours**: the window under test and the sibling that
supplies the differing focus history are both launched with a private
`/tmp/spool-fslive/…` config path. Ownership is proved by that config argument in
`ps eww`, and cleanup matches the same marker via `owned_ghostty_pids()`, so a
user Ghostty can never be focused, moved, resized or closed by this procedure.

Two orphaned owned fixtures from the previous task were found still alive
(pids 95675, 3100 — both carrying `/tmp/spool-fs-admission/…` config paths) and
were terminated with `SIGTERM` by their own pid. Operator inventory was diffed
immediately before and after and is **byte-identical**; the four remaining
Ghostty processes are all user-owned (no private config argument). Pre-cleanup
inventory archived as `operator-inventory-preparation.txt`.

## Review corrections applied (msg_e7fd55f28f66)

1. **Native identity binding.** AX → CG now uses `_AXUIElementGetWindow`, not
   geometry, and not `AXWindowNumber` (which returned 0 for real apps). Failure
   is reported as `focused_cg_ok:0` → UNKNOWN.
2. **Owned sibling fixture.** The differing source-Space focus history comes from
   a second owned Ghostty; no user window is touched. Ownership is proved by the
   private config path and cleanup is marker-matched.
3. **Analyser updated** to carry the unknown distinction and to state plainly
   that an unbound focus sample is UNKNOWN rather than geometry-inferred.

Restart permission noted: the debug-filter restart is authorized **once** root
grants the final hash and desktop slot — not yet granted.

## Review corrections applied (msg_824ffe884976 / msg_889615e4f57e)

1. **Global focus sampling added.** Every sample now carries the systemwide
   focused application pid and that application's focused window native CG id
   (`_AXUIElementGetWindow`), alongside the fixture-local values. Failures are
   reported as unknown with the raw AXError. Fixture-local focus is demoted to
   extra evidence, since an inactive app retains it.
2. **Running-binary proof fixed.** The running image is taken from `lsof`'s
   `txt` entry, not `stat` on the path. This immediately exposed that the live
   daemon is executing a superseded build (see above).
3. **Rate arithmetic demoted** to a planning estimate; coverage is decided by
   actual observed gaps and trace timing.
4. **Systemwide AX reliability pitfall** found and fixed (unconditional CG read).

## Requested from root

1. Desktop-slot grant.
2. The approved built sha256 to export as `OMP_DESKTOP_SLOT_HASH`.
3. Confirmation that the daemon may be restarted onto the **approved** build
   with the trace filter — required both for motion attribution and because the
   currently running image is a superseded build whose hash is unknown.
3. Confirmation that the daemon may be restarted with the trace filter above
   (required for motion attribution), or an explicit statement that motion will
   be reported **unverified** without it.
