# Native tab presentation: Bar implementation (plan A)

Date: 2026-09-20. Scope: `src/bar/**` only. Owner: Bar worker.
Plan: [native-tab-presentation-plan-2026-09-20.md](native-tab-presentation-plan-2026-09-20.md) §A.
RED regression source: `docs/reviews/evidence/native-tab-presentation-diagnosis-2026-09-20/bar-motion-regression.patch`.

## Result

Bar presentation identity is now separate from the native id its commands target.
A Space handover that only replaces a window's native surface is no longer
presented as one icon leaving and another arriving.

Verified: `cargo test -p spool -- bar::` → **138 passed; 0 failed**, exit 0.
`cargo check -p spool --tests` compiles. `cargo fmt` applied. No Clippy warnings
in `src/bar/**` (remaining warnings are in files owned by the ECS worker).

## Design

### Stable presentation key

`PresentationKey` (`src/bar/model.rs`) is the internal presentation identity:

- `Tracked(Entity)` — a window the ECS tracks, keyed by the full entity
  (index **and** generation), so a reused index is a different window.
- `SnapshotNative(WinID)` — the state document's own rows, which carry only a
  native id. The runtime projection in `BarStateParams::extract` replaces every
  such row with `Tracked` before layout, so this variant exists only so the
  document-only snapshot can be constructed at all, and for fixtures.

`BarWindow.key` carries it; `BarWindow.id` remains the mutable native binding the
commands target. `ItemKind::Window` carries both, and `VisualItem::key` matches
animation frames on the presentation key alone.

No fake entity, no synthetic raw row, and no identity heuristic was added.

### Only animation-relevant change animates

`BarMotion::retarget` compares the target against the frame already presented
with `same_animation`: panel geometry, each icon's rect, opacity, emphasis and
deck. Everything else a frame carries — native id, bundle id, title — is metadata
adopted immediately, with `active = false` and no transition. Metadata therefore
still updates at zero visual delta, while a genuine insert or removal still
animates exactly as before.

### Native operability, distinct from visibility

`BarWindow.native_operable` comes from the shared predicate the ECS worker owns:
`WindowUnavailable::excludes_from_layout_projection` for inclusion, and
`unavailable.is_none()` for operation eligibility. No new lifecycle predicate was
introduced.

- A pending (unresolved) window keeps its icon painted where it was, and is not a
  target — its only available native id names a surface that is gone.
- A window in an inactive Space stays operable: raising it is a real native
  operation, so hidden-Space action semantics are unchanged.
- `press_at` refuses a non-operable icon.
- `BarDrag::is_valid` ends a gesture when any captured member becomes
  unresolved or rebound, so an in-flight drag is cancelled on native binding loss
  or rebind and cannot dispatch a stale payload.
- `target_valid` refuses a drop anchor that is unresolved or rebound.

### Drag commands

`BarDrag` captures, at grab time, each payload icon's identity and native binding,
plus the captured column's anchor identity. Commands still carry the current
native id; the gesture is only allowed to end while those ids are still the
windows' bindings. `is_valid` and `preview_display` share one `source_column`
predicate (anchor identity + payload identities + length), so a gesture that
passes validity can always be previewed — a same-members/changed-anchor column is
invalid rather than a panic.

### Diagnostics

`spool::presentation_diagnostics` (DEBUG) names each retarget and each animated
tick with every icon's stable key, native id, rect and opacity, plus the entered
and left counts. Gated behind `tracing::enabled!` with an early return before any
allocation, so a disabled trace costs one branch and allocates nothing.

## Tests

Added to `src/bar/motion.rs`, `src/bar/drag.rs`, `src/bar/state.rs`,
`src/bar/runtime.rs`:

- Native-only rebind at fixed 10/40/70: no motion, no fade, no drift at every
  sampled tick, and the icon's hit target commands the **new** native id.
- A native id that moved between icons transfers no identity.
- Genuine insert/remove still enter and leave (drift plus fade).
- Reused entity index at a new generation does not inherit the previous icon.
- A column whose anchor was replaced invalidates the gesture (consistency
  regression for the shared predicate).
- A pending icon paints but dispatches no action; its Space is still a target.
- An in-flight drag is cancelled when its window loses its surface, and no stale
  command survives.
- A rebound window commands its new native id.
- Retained withdrawn icons are `!native_operable` while painted, and operable
  again once the surface is restored.

## Not done here (out of scope)

- Real-machine Finder/Ghostty acceptance and continuous capture (plan item 6).
- Overlay/border half of plan A and the shared presence lifecycle (ECS worker).
- Whole-tree integration test run (ECS worker owns final integration).
