# Hidden-Space layout: coordinator acceptance

Date: 2026-09-20. **Accepted for the tested Ghostty scenario.**
Implementation by OMP; source review, final build, and effective hardware run by
coordinator. Baseline: `/tmp/spool-hidden-layout-baseline-20260920`.

## Change and review

The fullscreen member already left the source strip and the layout already
computed its survivors' new frames. The coordinated commit gate nevertheless
required the Space to be visible. The red regression showed desired x=0 with
native x=400. The fix permits commits when a complete native inventory confirms
one connected display owns the Space, matching the strip's parent display.
Per-window hidden/minimized, fullscreen, unavailable identity, projection, and
transfer protections remain in place. No new animation or membership heuristic
was added; ordinary desired/presented/observed frame reconciliation is reused.

Review found no remaining blocking issue in the task's runtime delta
(`systems.rs`, `topology.rs`). Tests were strengthened after review to require
actual changed intent and pending desired geometry in negative cases. Worker
mutation checks made the unknown/ambiguous ownership tests fail when their guard
was removed/weakened. The existing width/height tests now require realization
while invisible and no focus/Space activation requests. ADR 0006's blanket
invisible-write impossibility statement was corrected during final review.

## Verification

- `cargo test --workspace`: 1348 passed, 2 existing ignored, zero failures.
- `cargo fmt --check`, `git diff --check`, `cargo build -p spool`: passed.
- OMP `cargo clippy`: passed with the pre-existing `events.rs:36`
  `doc_markdown` warning; no new warning reported.
- Live daemon PID 26935: mapped and disk inode 99956294; SHA-256
  `0540b3047d43bf383a01f3c73b15183e983bae7fbc904550b25b9f35a87fb064`.

## Hardware observations

Owned A: PID41186/WID79897. Owned B: PID41356/WID79904.
Source user Space1; native fullscreen Space900 created/retired by macOS.
B was bound by exact AX-to-CG identity before switching, and retained AX plus
independent WindowServer geometry agreed throughout the decisive phases.

| Phase | B native frame (x,y,w,h) | Source Space |
|---|---|---|
| Before fullscreen | 1058,38,854,1032 | visible |
| A fullscreen; gap closed | 196,38,854,1032 | invisible in native and Spool observations |
| Owned-column width edit | 196,38,974,1032 | still invisible |
| A restored/reinserted | 76,38,974,1032 | visible |

Logical frames include the configured 4-point padding per edge: for example the
hidden desired frame 192,34,862,1040 corresponds to native196,38,854,1032.
B moved left by exactly the vacated 862-point column span while source Space1
was invisible. Its owned column width then changed 862→982; native width changed
854→974 without switching back. The ownership check recorded only owned WID79904
in the mutated column.

After exit A rejoined Space1 once and ended at native1058,38,854,1032. B's native
right edge1050 leaves the configured gap8 before A. With source windows visible
and A back at its ordinary 854×1032 size, sampled A x positions were
196→785→1015→1029→1040→1048→1058, establishing intermediate restored-window motion.
This verifies intermediate frames, not a subjective smoothness/performance bound.

Across entry through the post-exit marker: 2906 systemwide AX focus samples,
zero unknown readings and zero samples outside A. Maximum sampling gap59.807ms;
a transient wholly inside such a gap cannot be excluded.

## Test limitations and cleanup

Two preparatory records are retained, not counted as passing fullscreen runs:
round1 hit a probe `cglist` missing-argument bug; round2's keyboard delivery was
rejected because its target was not focused. Neither entered fullscreen. The
coordinator fixed the probe, explicitly focused the owned fixture before input,
and ran one effective round trip (round3). Unsupported automatic verdicts are
not acceptance evidence; the coordinator read phase-marked raw samples directly.

The preparation OMP also violated its read-only scope by submitting width870 to
user column1, already870. Its desktop execution grant was withheld. The
coordinator independently read width870 and unchanged intent_revision3 before
restarting the daemon; incident evidence is retained. No claim of entirely
untouched user layout is made. Normal daemon restart and fixture admission can
reflow user windows.

All five fixture processes from the attempts were independently confirmed gone.
Round3 before/after operator WID/PID inventory is identical; owned fixtures are
absent. Original visible Space736 was restored; original Spaces1/736/885 remain.
Both OMP tasks settled and their owned terminals were released. Native write
support was tested with Ghostty only; other apps can still reject AX writes.

Evidence: [raw artifacts](evidence/hidden-space-layout-acceptance-2026-09-20/),
especially `coordinator-measurements.json`, `coordinator-running-binary.json`,
`round3/hidden-phase.json`, `round3/inspect-after-width-B.json`,
`round3/post-exit.json`, and `round3/samples.jsonl`.
