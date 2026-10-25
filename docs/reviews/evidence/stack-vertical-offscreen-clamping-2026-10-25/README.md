# Stack vertical-offscreen clamping evidence

This directory preserves the raw CLI snapshots, AX/CG measurements, harness
sources, and restoration checks for the
[vertical offscreen clamping review](../../stack-vertical-offscreen-clamping-2026-10-25.md).
`90-summary-mounted-intent-vs-realized.json` and `91-desired-observed-matrix.tsv`
are derived summaries; the numbered capture files remain the source observations.

## Observed environment

- macOS 27.0.1, build 26A434.
- Display id 1: bounds `1470x956`, usable frame `(x=4,y=38,w=1462,h=914)`.
- Live Spool daemon PID 9940 was not restarted during the probe.

The conclusions are limited to this macOS version and the current AX geometry
write path used by the temporary harness. They do not establish behavior for all
native APIs or other macOS versions. The live daemon also reported
`UnsupportedConstraint`, `commit_suspended=true`, and `realization=null` for the
probe windows, so the normal Spool commit path is not claimed as complete.

## Evidence status

- **Core clamp observation:** the recorded AX writes and native readbacks show
  `desired y=-157` becoming Spool `y=30` / CG `y=34`, with five top items fully
  overlapping. No realized frame below `y=0` was observed.
- **Explicit reveal:** **NOT PROVEN**. `key_alt_r.m` posts a real Option+R key
  event, but there is no command admission or execution receipt. The unchanged
  offset/focus snapshots before and after the attempt cannot distinguish an
  accepted no-op, an undelivered input, or accepted-but-unexecuted work.
- **Hit testing:** **NOT TESTED**. Click-through, z-order, raise behavior, and
  Accessibility navigation around the overlapping clamped windows remain design
  risks.
- **Order-out:** **NOT PROVEN**. No confirmable public AX path for window-level
  order-out was identified or tested.
- **Minimize fallback:** **NOT TESTED**. A Spool-caused parked minimization must
  remain distinct from a window that was already natively minimized, and unpark
  must not restore that pre-existing state.
- **Fullscreen:** excluded from this proposal per
  [ADR 0016](../../../adr/0016-native-fullscreen-is-a-window-fact.md). A fullscreen
  window belongs to no strip, so vertical parking must not alter its Space or
  geometry.

No receipt was created or inferred for the Option+R attempt. The raw evidence is
kept verbatim; the status fields above and in the JSON summary describe how it
may be interpreted.
