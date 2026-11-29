# Ticket 09 real-machine acceptance kit

Programmatic acceptance for the unified stand-in animation layer. Every verdict
is computed from a 60Hz `CGWindowListCopyWindowInfo(.optionAll)` stream, not
from screenshots or a single field read. Screenshots are supporting evidence
only.

## Instruments

| file | role |
| --- | --- |
| `sampler.swift` | polls CGWindowList every 16ms for selected pids; writes `{t,wid,pid,layer,onscreen,x,y,w,h}` per window per sample, plus display geometry and marker lines |
| `axmove.swift` | writes a real window frame through the Accessibility API (external drift for the reconcile scenario) |
| `drag.swift` | synthesises a left-button HID drag with per-step uptime timestamps (split-handle takeover) |
| `real_machine_acceptance.py` | prepares the canonical user Space, launches the probe AppKit helper (3 tiled windows), starts a temporary production daemon (`SPOOL_SYSTEM_PROBE_WINDOW_IDS`, temp socket/config/log/HOME), runs one scenario, reduces the stream to verdicts |
| `perf_burst.py` | repeated-swap workload under `samply record`, daemon CPU, WindowServer CPU, and the stopped-daemon WindowServer control |

All entries re-exec under `scripts/desktop-test-lock`. Nothing reads or writes
the user's Spool configuration; the daemon is built from the checkout under
test and stops through `.quit`.

## Judgment thresholds (programmatic)

- **monotonic approach**: per axis with >2pt total travel, no step moves away
  from the final target by more than `REVERSAL_TOL = 1.0pt`.
- **no >1-tick plateau**: identical stand-in bounds inside the moving interval
  never span more than `PLATEAU_TOL_MS = 50ms` (~3 frames at 60Hz, allowing
  sampling/WindowServer jitter).
- **real window off-screen anchor**: during the transition every sampled real
  window frame equals one anchor rect that does not intersect any display, and
  no visible intermediate frame exists before landing.
- **one-step landing**: origin tolerance 1pt, size tolerance 2pt against the
  target rect; the stand-in's last moving frame and the real window's landed
  frame both satisfy it.
- **retarget**: the stand-in never dwells on the first target for >50ms after
  the second command and never takes a step back toward it; final target is the
  newest layout.
- **takeover**: stand-in frames exist every tick during the drag (no >50ms
  gap), trailing-edge travel matches pointer travel 1:1 (max(8pt, 25%)), and
  exactly one stand-in serves the window.
- **animation off**: exactly one real-window bounds change per moved window, no
  off-screen anchor, no daemon stand-in at the trigger.

## Scenarios

`swap_once`, `swap_retarget`, `profile_set`, `insert`, `ratio_grow`,
`swap_window_frame_animation_off`, `instant_swap`, `instant_profile`,
`instant_insert`, `reconcile`, `drag_takeover`, `space_interrupt`.

```sh
python3 .scratch/design-standin-animation/real-machine/real_machine_acceptance.py --dry-run
python3 .scratch/design-standin-animation/real-machine/real_machine_acceptance.py --scenario all
python3 .scratch/design-standin-animation/real-machine/real_machine_acceptance.py --scenario swap_once
python3 .scratch/design-standin-animation/real-machine/real_machine_acceptance.py --scenario swap_retarget
```

Raw CG streams and screenshots stay in `.build/rm-t09/runs/<scenario>-<stamp>/`;
the reduced verdicts are written to `evidence/<scenario>.json` and
`evidence/run-summary.json`.

## Boundaries

- Single-display host: display-change interruption and second-display cases are
  environment-blocked, not simulated.
- Pixel-level "no desktop bare" is not asserted here; the stream proves
  continuous stand-in presence and the parked real window, screenshots are
  supporting evidence.
- Slot Drag's 60Hz trajectory is covered by its own contract case
  (`RM-INPUT-002`, which asserts the stand-in transition shape and exactly one
  interactive layout); this kit measures the same scheduler through the swap,
  profile, insert and ratio entries.
