# 0032. A window that declares no size constraints is not an unbounded window

- Status: Accepted
- Date: 2026-10-27
- Amended: 2026-10-28, to recognize `DBL_MAX` as an unbounded maximum on
  either axis without changing the undeclared-record or tiling-eligibility
  rules.
- Amended by
  [0057](0057-a-stated-column-width-outranks-a-pinned-placeholder.md): the pin is
  a placeholder, so a column that states a width for itself outranks it. The
  undeclared answer, the placement rule, and the refusal to read "undeclared" as
  "unbounded" are unchanged.
- Narrows the *evidence* vocabulary of
  [0023](0023-axis-fit-and-stack-deck-presentation.md) and the *pending* rule of
  [0024](0024-tiling-eligibility-floating-and-deck-commands.md) without changing
  either decision: `Unknown` still never becomes a bound, and a column whose width
  intent cannot be projected still publishes no guessed frame.

## Context

A Chrome window created with `⌘N` on a real machine stayed `pending_unknown` for
minutes: `space layout inspect --source spool --show presentation` reported
`eligibility.kind=pending_unknown`, `horizontal_evidence.kind=unknown`,
`width_status.kind=not_diagnostic_tiled`, and `default layout inspect` reported
`width_projection.blocked=UnsupportedConstraint`. The window kept the cascaded
frame macOS gave it, overlapping the column that had been focused before it, and
nothing ever recovered. Spool's log carried one line at admission and nothing
afterwards.

A read-only probe against the `WindowServer` (same private API Spool already
calls, from a separate process, no state change) showed why:

```text
window 34344 min=(626,469) max=(100000,100000) current=(1254,1033)
window 34352 min=(0,0)     max=(0,0)         current=(0,0)
```

Window 34344 declares a real package (maximum `100000` is the unbounded
sentinel). Window 34352 declares **nothing**: every field of its record is zero.
The FFI comment on `SLSWindowIteratorGetConstraints` says exactly that —
"all-zero output means the window has no declared constraint package, not that
the call failed" — but `size_range_from_native` folded that case into
`WindowSizeRangeObservation::Unusable`, and the refresh loop treated `Unusable`
as a transient miss: keep the previous answer, retry in 2s, log nothing.

That created a deadlock with no observable exit:

1. Spool may not write a frame to a window whose constraints it does not know, so
   it waits.
2. A `WindowServer` window only publishes a constraint package once something
   resizes it, so nothing publishes one.
3. Nothing resizes it because Spool is waiting.

The state is therefore not "not yet": it is a stable, legitimate answer that must
be reported and acted on.

A later read-only probe found that the maximum sentinel is not universal. Finder
window 39829 (pid 52850) returned a successful record with
`min=(316,200)`, `max=(DBL_MAX,DBL_MAX)`, and `current=(910,906)`. The previous
adapter accepted only the exact `100000` maximum and classified every larger
finite value as `Unusable`, so a perfectly usable Finder declaration could not
enter the column for the first time.

## Decision

### 1. Three answers, not two

`WindowSizeRangeObservation` and `NativeWindowSizeRange` gain a variant between
"an answer with bounds" and "no answer":

| Observation | Meaning |
| --- | --- |
| `Bounded(range)` / `Known(range)` | a declared interval |
| `Unbounded` / `KnownUnbounded` | a declared absence of bounds |
| `Undeclared` / `Undeclared` | the window declares no constraint package |
| `Unusable` (observation only) | a present but malformed record |
| absent map entry / `Err` → `Unknown` | no answer was read |

`Undeclared` is never collapsed into `Unknown` (it *is* an answer, so retrying it
as if it were a gap hides a stable state) and never into `KnownUnbounded` (the
window stated nothing, so nothing may be assumed about its limits).

### 2. `Unknown` and the observable fallback are two different questions

These are separate and must stay separate:

- **"What may the layout publish for this window?"** A window whose *width intent*
  cannot be projected publishes no frame of its own. Its already-observed width
  may still anchor the columns after it, so those keep real coordinates instead of
  a made-up edge. This is a *presentation* fallback: it is never written to
  intent, and it never authorizes a native write for the blocked window.
- **"What may the layout assume about this window's limits?"** Nothing. `Unknown`
  and `Undeclared` both state no bound, so neither can justify a chosen width, and
  a malformed or missing read never revokes a previously accepted interval.

The observed width used as an anchor is the width of the observed frame
(`checked_frame_size(observed).x`), never the frame's origin. The two were
confused once while reading this code; an origin is a position in global
coordinates and using it as a width would place every following column on a
fabricated edge.

### 3. An undeclared window keeps its own size and takes its own slot

For `Undeclared`, the one size the layout can trust is the size the window
already presents:

- `sync_window_width_constraints` pins the member's slot width to its own
  observed size (`WidthConstraint::Interval { min: own, max: own }`), and
  `sync_stack_height_constraints` pins its item height the same way.
- The column therefore projects (`width_ready = true`), the window is placed in
  its column, and the commit is a **reposition that preserves the size** rather
  than a resize on an inferred bound.
- If the window's own size is not observed (`Bounds` absent or non-positive) the
  constraint stays `Unsupported`, the column publishes nothing, and the window is
  held exactly as an `Unknown` window is. A stack whose members pin different
  sizes conflicts and blocks the same way.
- The width intent is never edited; it takes over unchanged once a real interval
  arrives.

`Unknown` keeps the stricter rule of [0023](0023-axis-fit-and-stack-deck-presentation.md)
§344: no executable target, no new native effect. Only the *undeclared* answer,
which is an answer, moves a window by reposition.

### 4. A record that never becomes usable is reported, not retried silently

`refresh_native_window_size_ranges` keeps a bounded ledger keyed by window id and
reports transitions only:

- `INFO` on entering a gap kind (`missing`, `unusable`, `query failed`) — a gap
  kind change is news even if the streak restarts;
- `INFO` again on a geometric ladder while the same gap persists (2, 10, 60, 600
  refreshes ≈ 4s, 20s, 2min, 20min at the 2s interval). A gap that outlives the
  ladder stays silent; the state itself remains readable through inspection.
- `INFO` on `Undeclared` the first time it is seen for a window, and again when
  the record later declares a real interval;
- `INFO` when a gap or an undeclared record ends, carrying the interval that
  ended it;
- `DEBUG` for every accepted change, as before.

Each window logs at most a handful of records per state, so the 2s refresh cannot
become a log stream.

### 5. Diagnostics name the answer

`window inspect --show tabs` and `space layout inspect --show presentation`
report `native_range.kind = "undeclared"` and the participation evidence as
`Undeclared`, so "the platform says this window declares nothing" is
distinguishable from "no answer has been accepted yet".

### 6. Native maximum sentinels are axis-local

`size_range_from_native` recognizes exactly two maximum sentinels: `100000`, the
previously observed value, and `f64::MAX`, the Rust representation of C
`DBL_MAX`. Recognition is per axis, so `max=(DBL_MAX,600)` maps to
`(i32::MAX,600)`, while the other order maps to `(600,i32::MAX)`. Zero minima
with sentinel maxima on both axes remain the canonical `Unbounded` record.

The comparison is exact. A value one representable step below `f64::MAX`,
positive infinity, or any other value above `100000` is never promoted to "no
upper bound". Positive infinity fails the finite check; every other
unrecognized value above `100000` is `Unusable`, because it lies past the whole
observed sentinel vocabulary, so the adapter cannot classify it as either a
declared cap or a declaration of no cap. Refusing it preserves the distinction
between a declared maximum and the absence of one instead of inventing a
tolerance. This is a general sentinel rule, not a Finder bundle special case;
tiling eligibility policy is unchanged.

## Consequences

- A new window whose `WindowServer` record is all-zero is placed in its column and
  keeps its own size, instead of lingering over its neighbour forever.
- A window that really does have no answer (`Unknown`) still never gets a guessed
  frame, and a missing or malformed read still cannot revoke known evidence.
- The observable fallback for an `Unknown` column still only anchors later
  columns; those can be published at a coordinate the still-held window does not
  occupy. That residual overlap is the accepted price of refusing to write to a
  window whose limits are unknown, and it now ends as soon as the record answers
  anything at all.
- Nothing here chooses a width from an absent bound, so
  [0023](0023-axis-fit-and-stack-deck-presentation.md)'s "`Unknown` is not
  `KnownUnbounded`" rule and [0011](0011-realization-outcomes-and-alignment.md)'s
  alignment ownership are unchanged.
- A window that declares a real finite maximum above `100000` is still
  `Unusable`, and therefore still `pending_unknown`, because that value is
  indistinguishable from a sentinel outside the observed vocabulary. This
  residual gap is deliberate: it is bounded by the sentinel vocabulary, not by
  the window's real limits, and it ends as soon as the record answers within
  that vocabulary.

## Evidence

- Live, read-only: the all-zero record above, taken from the `WindowServer` by a
  separate process while the stuck window was `pending_unknown`.
- Live, read-only: Finder window 39829 (pid 52850), with a successful
  `SLSWindowIteratorGetConstraints` call returning
  `min=(316,200)`, `max=(DBL_MAX,DBL_MAX)`, and `current=(910,906)`.
- `src/tests/unknown_member_layout.rs` pins the anchor width, the stability of
  ready columns, the strip-overflow case, `Unknown → Known` recovery, missing and
  malformed records never revoking a known interval, the undeclared
  reposition-not-resize placement, and the ledger classification.
- `src/manager.rs` unit tests pin the all-zero record as `Undeclared`, both
  native maximum sentinels (including independent axes and `DBL_MAX`), and keep
  every genuinely malformed record, near-sentinel, infinite, and unrecognized
  large maximum value `Unusable`.
