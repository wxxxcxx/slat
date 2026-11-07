# Request to root: presentation trace fields and capture limits

Date: 2026-09-20. From the acceptance-harness dispatch (`task_8698951177e3`) to
root. Read-only observation; nothing here asks root to change production code.

## 1. Bar per-icon trace is not recoverable natively

`hiddenobs cglist <daemon-pid>` returns exactly two daemon windows:

| wid | layer | size |
|---|---|---|
| 79762 | 25 | 1920 × 38 |
| 79763 | 8 | 1920 × 1080 |

The Bar and the overlay are each **one** CG window. Per-icon rectangles, the
animation key, per-icon opacity and overlay decisions therefore cannot be
observed from the WindowServer list at any sample rate; they exist only inside
the daemon. Sampling those two windows can show only whole-surface alpha and
frame, which cannot falsify the diagnosis (icons moving 40 → 70 with fading
opacity inside an unchanged Bar rect).

## 2. Fields the harness needs, per animation tick

Requested from the implementation worker's gated namespace
(`spool::presentation_diagnostics`, following the existing
`spool::focus_diagnostics` pattern of `debug!` behind `tracing::enabled!`), one
line per changed presentation frame:

- **Bar item**: stable logical key (the plan's "stable identity" — entity-based
  or equivalent), the current native id bound to that key, `rect {x,y,w,h}`,
  `opacity`, `emphasis`, `deck`.
- **Bar surface**: item order as keys, and the Bar's own rect, so a reorder is
  distinguishable from a pure repaint.
- **Overlay**: per Space, the decision (published target `window_id` +
  `CGRect`, or the explicit empty/withdrawn decision), and whether the entry is
  Ready / Pending / Removed.
- **Handover**: pair confirmation or refusal, with the entity preserved and the
  native id before/after.

Two properties matter more than the field list:

1. The line must be emitted on the frames where the **intermediate** state
   exists, not only on settled state. A trace that prints only the final
   agreement cannot show a transient withdrawal.
2. It must carry a monotonic timestamp, so the harness can align it with
   `samples.jsonl` by wall clock and with `markers.txt` boundaries.

Until this exists, `log.jsonl` will contain only `focus_diagnostics` lines and
zero matched presentation lines. That is reported as *not emitted*, never as
"no event occurred" — the harness will not turn a missing trace into a pass.

## 3. Log destination and level

The running daemon (pid 26935, started 14:29:44) writes to
`docs/reviews/evidence/hidden-space-layout-acceptance-2026-09-20/daemon.log`, but
that log is **not** the launchd destination. The installed agent
`~/Library/LaunchAgents/com.wxxxcxx.spool.plist` specifies
`StandardOutPath=/tmp/com.wxxxcxx.spool_501.out.log` and
`EnvironmentVariables.RUST_LOG=info`. The daemon is therefore running outside
that plist (foreground/manual launch) with a filter that admits DEBUG and TRACE:
the current log contains 13,112 DEBUG lines, the newest ~1 s before this check.

Two consequences root must handle:

1. **Do not assume the trace survives a restart.** If root restarts onto the
   approved build through the plist, `RUST_LOG` reverts to `info` and the
   `debug!`-gated `spool::presentation_diagnostics` namespace will emit nothing.
   Start the harness only after confirming the effective filter admits DEBUG on
   the running daemon — the harness itself cannot read a process's environment
   on this OS (`ps -E` is unsupported), so this is a root-only check.
2. **Avoid a restart mid-run.** `sampler.py` resolves the log path and starts
   tailing from the current offset at run start; a restart changes the path or
   truncates the stream and the tail goes silently short. The harness records
   `log.jsonl` open/read failures, so this shows up as a failure rather than as
   a quiet absence, but the run should still be discarded.

## 4. Display id for video capture

`screencapture -v -V<seconds> -D<n>` needs the display ordinal. The harness
takes `-D1`; the live session reports one display (id 2, 1920 × 1050 at
`y=30`). Root should confirm that the display under test is ordinal 1, since a
wrong `-D` yields a recording of a different display rather than an error.

## 5. Fixture ownership stays with root

The wrapper cannot itself distinguish "all Finder windows of pid N" from "the
fixture". Both the launch-time config path (Ghostty) and the before/after CG
inventory difference (Finder) must be produced by root and passed as explicit
`--target label:pid:wid` specs. The wrapper will refuse to guess; it has no
ownership inference and no fallback that treats a pid's whole window set as
owned.

## 6. Screen recording is a witness, not the evidence

Screen recording supplements the traces; it does not replace sample-indexed
phases, because a video at unstated frame timing cannot bound a 32–192 ms
transient that the sampler's measured 8–82 ms gaps already partly constrain.
Sampling gaps are reported for every run so a reviewer can see what was and was
not covered.
