# Coordinator review checkpoints

Review base: `/tmp/spool-presentation-baseline-20260920`, captured before this implementation from an already dirty checkout. HEAD is not the task base.

## Before-fix hardware evidence

The original daemon (PID 26935, inode 99956294, SHA256 in baseline.json) remains the pre-fix reference. Finder and Ghostty each completed six verified switches in isolated coordinator-owned tabs. Exact native IDs and cleanup ownership are in the fixture manifests. Each run includes 60fps screen video and ~120Hz native sampling; maximum observed sampling gaps are recorded, not assumed to be 8ms.

Native outer geometry stayed constant while visible. The matched overlay empty-target intervals were Finder 57.040–78.726ms (five matched intervals), Ghostty 72.124–90.463ms (five matched intervals). Counts exclude any first transition without a previous target in the bounded log slice. Ghostty Bar crop was visually inspected and shows the old/new middle icon drifting toward/from the last icon position.

## Implementation review findings sent to OMP

- Full Entity generation must key Bar presentation; native ID remains mutable command metadata.
- Pending icons must reject press, in-flight gesture release, and pending/rebound drop anchors.
- Drag validity must share the same column-anchor predicate as preview; otherwise selected-anchor change can pass validation and panic in preview.
- Retained border must be bounded even when existing hidden/minimized slot policy retains layout membership. Its expiry must invalidate overlay publication.
- Presentation and deferred disposal must use the first departure instant, not two sequential 100ms intervals. Source-bound paired handover is the only extension; target intake alone is not evidence for the departing incarnation.
- Retain only last confirmed observation, never desired/presented frame as an invented native observation.
- Correction from deeper source tracing: overlay target_id is bookkeeping, not an OS ordering anchor. needs_order compared this native ID and unnecessarily executed alpha0/rebind/alpha1 on the overlay itself. Stable logical identity must govern ordering; ID-only change needs no new native-anchor API.
- Regression assertions must exercise real effects: a minimized assertion that always evaluated false and a close test shorter than intake grace were returned for correction.

Status: implementation and tests in progress; this checkpoint is not an acceptance verdict.

## Real-machine checkpoint: candidate 39020528, 2026-09-20 09:00 UTC

- Candidate source frozen at `/tmp/spool-presentation-candidate-source/src`; daemon86508 and later raw-trace daemon15062 mapped inode100098572, SHA256390205289a1528f94060312249c819644737b03edf5b9d7b67f633c7697f5730.
- Finder `finder-after-1`: six verified swaps, single203v0, twelve Bar retargets without motion/entry/exit, 35Observed+6Retained overlay targets, no withdrawn target, 2871 native samples. Bar montage visually inspected: stable Finder icon position/opacity. This is provisional, not final-code acceptance.
- Ghostty `ghostty-after-1`: fourth switch misses rebind and admits248v0. `ghostty-after-2` confirms ensuing icon/layout movement. Overall acceptance FAILED.
- `ghostty-raw-1/daemon-slice.log` identifies the event loss at08:58:46.674: Created80868, Destroyed80886, Destroyed80892. Callback greedily consumes80868 with80886; ECS rejects untracked80886, so valid source80892 loses partner. Native census/AX snapshot identifies80886 as an auxiliary input-method popup (layer3 in observation, untracked). Those observations diagnose the interfering event, NOT a new identity predicate.
- Fix assigned to OMP ctx_aab04a5b0446: preserve raw halves and perform pairing after managed-source/admissible-target qualification in ECS; keep original timestamps, existing bounds and guards; reject ambiguity. No timer expansion or alternate identity heuristic.

Pixel verification: Finder-before left-border crop1978:200:12:400 has zero-blue frames134-135,210-211,354-357,431-432,501-502 out of1196. Candidate Finder-after-1 same verified segment stays blue in all1317 frames (2000-2004 matching pixels). This checks that segment, not every border pixel. Root targeted presentation_hold:: run:12passed, exit0, /tmp/spool-root-hold-final.log.

## Core raw-intake review follow-up

The first C implementation passed 1249 tests (2 ignored), but root identified two additional transaction-order issues before live acceptance: release_staged selected the first edge by joined WinID rather than the classified eligible edge; and Commit classification consumed raw half tokens even when native validation still returned Wait. C was reused under ctx_3a34ae0db8fe to fix these; D remains the independent test owner. No live acceptance of this source revision is claimed. The prior candidate PID 15062 remains running pending final reviewed build.
