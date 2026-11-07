# Native tab handover — real-environment acceptance, 2026-09-20

## Verdict

Subsequent concurrent testing [reproduced a Finder selected-close failure](native-tab-concurrent-desktop-verification-2026-09-20.md).
The following historical pass is not a current blanket acceptance verdict.

**Scoped pass; whole-desktop transient acceptance incomplete (audit correction).** The original tester reported 50 native-tab handovers across a
dedicated Ghostty fixture, a dedicated Finder fixture and the operator's own
Ghostty instance. The reported handovers preserved the continuing window's column
identity, ordinal, width intent and sampled native frame; no sampled column drift was detected, no
column was created or duplicated, no phantom Space entry appeared, and no
genuine independent window was merged. This is the first run in which the
previously failing Finder add/close cycles keep column identity and width, and
in which Ghostty tab switching could actually be driven and verified.

Scope statement, so the result is not over-read: this is evidence about the
handover path under the exercised operations. It does not claim every possible
native-tab interaction (fullscreen, Mission Control entry mid-flight, dragged
tabs between windows) is covered; the unexercised items are listed under
[Not covered](#not-covered).

## Build under test

- Working tree `f657562` plus the existing uncommitted native-tab changes. No
  runtime source was edited during this acceptance.
- Debug binary SHA-256 `4f0642b880d12a53807feea5fcc17b7c083a431f3af02e2eeeda9ac3e9a070ca`.
- **The previously running daemon was stale and was replaced.** PID 9982 had
  started at 01:00:50 holding an unlinked older executable (inode `99597772`);
  the on-disk build is inode `99630432`. The daemon was stopped and restarted
  from `target/debug/spool` (new PID 72386), and the running inode was verified
  to equal the on-disk build before any test began. Testing the earlier process
  would have measured the previous implementation.
- Daemon log level `debug`; handover rebinds are visible as
  `replace_target: rebound native target from Space handover without editing layout`.
- Environment: macOS, one 1920×1080 display, Space 1 (user) plus fullscreen
  Spaces 576 and 736. Space 1 was the working Space throughout.

## Method and evidence

`orca computer` drove the native UI; two purpose-built probes recorded native
truth independently of Spool:

- `cgprobe` — CoreGraphics window list (id, pid, `kCGWindowIsOnscreen`, layer,
  alpha, exact bounds) for a pid, ~65 ms per sample. Note: `kCGWindowIsOnscreen`
  is a `CFBoolean`; a numeric read silently yields false, which is why an early
  probe revision reported the whole desktop as offscreen.
- `axprobe` — AX window list for a pid (role, subrole, title, position, size,
  `AXTabBar` presence).

Audit correction: timestamps show typical median sample intervals of 255–311 ms
(the 120 ms value was an additional sleep, excluding collection time). Commands
complete before the sequential samples begin. Samples do not establish motion
during input execution or between observations. CG collection was limited to
the fixture PID; cross-application native frames were not captured. Each
sample stores native surfaces, AX state, every Space's full column list and the
tracked Spool rows. 1003 non-injected samples were archived. The previously reported 1104 included
101 synthetic fault-injection samples, which are controls, not real observations;
compressed raw samples are in
[evidence/native-tabs-2026-09-20-handover](evidence/native-tabs-2026-09-20-handover).

Three independent analysers were used, and their discriminating power was
established before trusting a pass:

1. `check3.py` — the core invariant: a continuing fixture window keeps its
   owning column identity; also flags duplicate ownership, phantom Spaces,
   transient unavailability and unexplained ordinal/width change.
2. `frames2.py` — exact native-frame equality between the outgoing and incoming
   surface of each handover, scoped to the fixture's own column so another
   window of the same pid cannot be mistaken for a handover.
3. `neighbours.py` — compares captured frames and column metadata. Historical
   captures only contain the fixture PID, so this cannot establish stability of
   other applications' native frames. The corrected checker reports INCOMPLETE
   for these captures rather than implying whole-desktop acceptance.

**Positive control.** `check3.py` was run against a copy of a real, passing
Finder run with the historical failure injected (owner column id replaced and
width increased by 8 at one close). It reports `P1 ... owner moved ('1', 10) ->
[('1', 99)]` on every subsequent sample. The analyser therefore detects exactly
the defect class the operator reported; its pass on the real runs is
informative rather than vacuous. The injected file is retained as
`steps-injected-bug.jsonl.gz`.

Fixtures were isolated: Ghostty was launched with its own `--config-file`
(`window-save-state = never`, no restore) so it created a fresh process rather
than reusing restored state; the Finder fixture was a new window on a temporary
directory. Operator windows were never closed: the operator's Ghostty instance,
the operator's `home-cortex` Finder window and all other windows were left
running, and the desktop was restored to its original seven-column shape at the
end.

## Results

Per-target matrix. "handovers" counts surface substitutions actually observed on
the fixture's own column, each verified frame-exact.

| Target | Operation | Handovers | Result |
| --- | --- | ---: | --- |
| Ghostty fixture | 1→2→1 add/close cycles ×3 | 6 | pass |
| Ghostty fixture | add, Cmd+1, Cmd+2, close-selected, repeat | 6 | pass |
| Ghostty fixture | 4 tabs, select middle, close middle, collapse to 1 | 8 | pass |
| Ghostty fixture | rapid-fire 6×add + 6×close at 250 ms | — | pass (no drift) |
| Ghostty fixture | Cmd+N genuine independent window | — | pass (new column 9, no merge) |
| Ghostty fixture | tab add across Space leave/return | 2 | pass |
| Operator's Ghostty | add/close on the running instance | 2 | pass |
| Operator's Ghostty | add, leave Space, return, close | 2 | pass |
| Finder fixture | add/close cycles ×3 then ×4 | 14 | pass |
| Finder fixture | Cmd+T, Ctrl+Tab, Ctrl+Shift+Tab, close | 6 | pass |
| Finder fixture | selected-tab close, then add/close rebuild | 3 | pass |
| Finder fixture | Cmd+N genuine independent window | — | pass (new column 11) |

Invariants confirmed across every sampled transition:

- **Column identity.** The fixture's owning column id never changed while the
  chain continued — Finder stayed in column 10 (ordinal 3, width intent 928)
  across all 7 cycles, the exact case that previously produced column ids
  14→17→20 with width 928→936→944.
- **Order and width.** No column's ordinal or width changed during any
  tab-only operation. Ordinals shift only when a genuinely new independent
  window is added, which is correct reflow.
- **Frames and padding.** All 50 handovers replaced the surface at an identical
  rectangle. Observed frame is inset from the column slot by exactly 8 pt
  (column 918 / frame 910; column 928 / frame 920), consistent with the
  configured `horizontal_padding = 4`, so the original padding is preserved
  rather than reseeded from the successor.
- **Neighbourhood.** Zero unexplained motion among captured same-PID frames
  and zero unrelated column metadata changes. Other applications' native-frame
  motion was not measured, so the operator's whole-desktop concern remains open.
- **Duplicates and residue.** No native id ever occupied two columns at once.
  Superseded surfaces do persist offscreen (Ghostty keeps old surfaces alive at
  their last rectangle, `onscreen=false`); Spool does not track them and they
  did not affect layout. Their presence is native behaviour, not a Spool entry.
- **Spaces.** Space switches (1↔736, 1↔576) and a tab added immediately before
  leaving a Space produced no layout change, no cross-Space column, and no false
  merge. The sampled frame was preserved on return. These samples do not establish
  whether an edge was pending, canceled or freshly observed. No fixture window ever appeared outside
  Space 1, and no columns appeared in Spaces 576/736.
- **Focus and raises.** Stale-target focus was refused: `window focus 74840`
  after 74840 had been superseded emitted `window is not tracked` and made no
  change, which is the ADR's intended "refuse to operate through a stale
  target". No extra raise was reported; these captures do not contain a complete native
  raise trace. The handover path logged no focus or activation request of its own.

Daemon log over the session contained exactly one class of warning: the
stale-target refusal above, which the harness itself induced deliberately. The
only other warning seen was a single transient AX read failure
(`MacOS Error Code: -25202`) on a successor that had not yet become queryable;
it did not affect the outcome.

## Negative controls and risks

- **Genuine independent window.** Ghostty `Cmd+N` produced a separate native
  window in a **new** column (9) while the original kept column 8; Finder
  `Cmd+N` likewise produced column 11. The original column identity was intact
  in both cases — no false merge.
- **Ineffective input must not be scored as a pass.** Finder does not switch
  tabs with `Cmd+1`/`Cmd+2`; those produced no surface change and are recorded
  as ineffective, matching the retracted earlier finding. Switching was
  subsequently proven with `Ctrl+Tab` / `Ctrl+Shift+Tab`, which do change the
  selected surface. A "no layout change" observation is only counted where the
  native surface demonstrably changed.
- **Rapid operations.** Six adds and six closes at ~250 ms spacing left the
  final state identical to the pre-burst state, with no column or width drift.
- **Documented residual risks, not exercised.** Late or lost Space events,
  Mission Control entry during a pending edge, fullscreen transitions, tab
  dragged out into its own window, and multi-display handover remain acceptance
  risks per ADR 0013. None is claimed as verified here.

## Not covered

Fullscreen Spaces as a tab-change subject; Mission Control entered while an edge
is pending; dragging a tab out to become a separate window; multiple displays;
Safari or Terminal; and behaviour when the two-second pending deadline is
exceeded by a genuinely late successor. Visual smoothness of the animation, cross-application native-frame stability
and sub-sample transients were not judged; the historical evidence is sequential
state and fixture-PID frame based. Supplemental testing has been requested.

## Artifacts

- Compressed raw samples and analysers:
  [evidence/native-tabs-2026-09-20-handover](evidence/native-tabs-2026-09-20-handover)
  (`steps-*.jsonl.gz`, `cgprobe.c`, `axprobe.c`, `check3.py`, `frames2.py`,
  `neighbours.py`, `desktopdiff.py`, `observe.py`).
- Prior failing evidence (retained, unchanged):
  [evidence/native-tabs-2026-09-20](evidence/native-tabs-2026-09-20).
- Implementation record:
  [native-tab-handover-only-implementation-2026-09-20](native-tab-handover-only-implementation-2026-09-20.md).
- Decision: [ADR 0013](../adr/0013-space-handover-only-native-identity.md).
