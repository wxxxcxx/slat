# Hidden-Space native window write: reviewed result

**Result: supported in this hardware test with Ghostty.** While its owning Space
remained invisible, an existing AX window reference accepted position and size
writes. Independent AX and WindowServer readback both reflected the requested
geometry; the target remained offscreen and the frontmost application stayed
Orca. This is not a claim about every application.

## Experiment

OMP created owned Ghostty window WID 79145 / PID 70846. The probe bound its AX
reference using `_AXUIElementGetWindow` while visible, switched from user Space
1 to existing Space 736, and wrote `AXPosition` and `AXSize` without raising or
activating the target. No temporary Space was needed. The current development
daemon remained running; no Spool runtime source was changed.

| Run | Hidden starting geometry (x,y,w,h) | Requested and AX/CG readback | Target onscreen |
| --- | --- | --- | --- |
| 1 | 300,38,700,1032 | 300,200,700,500 | false |
| 2 | 300,200,700,500 | 350,250,600,450 | false |
| Final corrected probe | 1608,38,700,1032 | 420,180,560,400 | false |

Both writes returned `kAXErrorSuccess` in each run. System Events reported
frontmost PID 88508 before and after hidden writes. The CG ordering observation
is not an authoritative focused-window identity; no continuous focus trace was
collected. Native Space observations in the final log independently record the
source as invisible. Partial native collection errors remain in that raw log.

## Important limits

- The successful path used a reference retained from before the Space switch.
  Re-enumeration did not resolve the hidden window, but the helper collapsed AX
  errors into a null result/count zero. It therefore does **not** prove an empty
  AXWindows list, universal enumeration failure, or impossibility of obtaining
  another reference while hidden.
- Hidden write success is separate from persistence after returning. Run 2's
  first post-return read still showed the written rectangle. In the final run,
  the first post-return read showed y=38 and height=1032 instead of y=180 and
  height=400. The driver then erroneously invoked the writer again in a phase
  labeled read-only. Those later values are not persistence evidence. This
  experiment does not attribute the intervening adjustment to a specific writer.
- Initial scripts contained CLI syntax/JSON parsing errors, and the first probe
  had a CFNumber destination-width bug corrected in the final probe. Historical
  logs/drivers are evidence of what ran, not polished reusable automation.
- The original fullscreen slot-gap symptom was not diagnosed. The code at
  `src/ecs/systems.rs:1800` has an explicit visible-Space frame-commit guard;
  this is an implementation choice, not proof of macOS impossibility. It is an
  effects gate, not proof that retained layout state admission is visibility-bound.
  This test does not establish that it is the only cause of the reported gap.

## Cleanup and review

The owned fixture was closed. Comparing before/after inventory leaves the same
operator WID/PID pairs; only 79145 / 70846 was removed. Space topology was not
created/deleted. Daemon PID 15384 and build
`b47a1e6a27179ff75bbf8abf37bcfbae52920a33db352d2e18530344c48b216d`
were unchanged.

OMP also mistakenly issued an out-of-scope user column-width mutation while
investigating the CLI. It restored column 1 to `Absolute 870`; the coordinator
independently confirmed width intent/effective width 870 after completion.
No claim of entirely untouched user layout is made. Further testing was stopped.

Evidence: [raw logs and probe](evidence/hidden-space-layout-native-write-test-2026-09-20/).
`sequence-wid-1.log` and `sequence-wid-2.log` show the first two hidden writes;
`final-native-write.log` contains the corrected probe and the explicitly
non-read-only final return phase. `hiddenwid.c` is the native probe source.
