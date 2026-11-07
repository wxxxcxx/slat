# An identity source falls back in place; the entity outlives it

Status: **Superseded by [ADR 0013](0013-space-handover-only-native-identity.md)**
(2026-09-20). The retained chrome object is no longer an identity predicate; it
survives only as a private write/raise safety check. What stays true from this
decision is that the *entity* outlives its surfaces and that a destroyed chrome
object is not a new window. What it decided here — that the anchor's `CFHash` is
the window's own identity and that `replacement_source` matches candidates by it
— is withdrawn. Keep reading it as the record of the measurements, not as the
current contract.

Originally: Accepted and implemented, 2026-09-19. The implementation was
`WindowApi::retained_identity`, the `RetainedAnchor` cache with
`retained_chrome_is_gone` and `invalidate_retained_anchor`, and the dead-anchor
fallback in `represented_window_id` (`src/manager/windows.rs`); the
`retained_identity_match` rule in `replacement_source` (`src/ecs/triggers.rs`);
and the contract text in [WINDOW_POLICY.md](../WINDOW_POLICY.md), section
"窗口跟踪证据阶梯". Measurements are in
[window-identity-2026-09-16.md](../research/window-identity-2026-09-16.md) §6 and
[window-identity-yabai-rift-paper-2026-09-18.md](../research/window-identity-yabai-rift-paper-2026-09-18.md).
Regression: `a_window_whose_retained_chrome_died_keeps_its_slot`,
`a_retained_chrome_identity_outranks_ambiguous_publication_evidence` and
`identical_geometry_surfaces_are_resolved_by_the_retained_anchor`
(`src/tests/independent_windows.rs`), and
`only_a_destroyed_retained_object_falls_back_to_the_window_itself`
(`src/manager/windows.rs`).

## Context

Spool tracks an **entity** — a window as a layout member, with a column or stack
slot, a focus position and a Bar identity. Every native handle that entity rests
on is supplied by the application and can change under it without the window
ending:

- A native tab change publishes a **different window element with a different
  window number**. Finder and Ghostty do this per tab selection; Chrome does not,
  because it draws tabs inside one window.
- Finder **destroys the `AXTabGroup` it handed out** when the tab bar collapses to
  a single tab. A read of that object then answers `kAXErrorInvalidUIElement`
  (`-25202`).
- The published window element and its window number are therefore a *surface*,
  not the window, and the surface is recycled by the window server.

No single key survives all of this. The measured strength order is: a retained
chrome object (survives tab changes), a one-to-one publication withdrawal, a
window number (a candidate within a process lifetime, never an identity), the
element `CFHash` (a surface generation), and geometry or `onscreen` (corroboration
only). Geometry cannot be promoted: two distinct surfaces were measured with
bit-identical frames (window numbers 64090/62245 and 69066/69160).

Reading an identity-rule failure as "this must be a new window" is a concrete,
visible cost: Finder's tab-bar collapse is a purely cosmetic change, and Spool
would answer it with a new column and a re-tab.

## Decision

**Identity is an evidence ladder, not one key.** Each layer is used at its own
strength, and the strongest available layer decides continuity.

**A layer that disappears falls back in place.** An entity does not end because an
identity source disappeared or answered an error. When the retained chrome object
is destroyed, the entity keeps its slot, focus and Bar identity; only the control
target is recomputed, falling back to the window element itself, while the
identity source yields nothing until the anchor is resolved again (a destroyed
anchor keeps its cached hash only until a validation read invalidates it, and
no new candidate can carry that hash again). If the anchor
reappears later, the same entity switches back to it, by the ordinary
"same entity, new control target" rule.

**Only destruction of the window ends the entity.** The window server no longer
owning the window, or a confirmed application/window destruction, is that proof.
`kAXErrorCannotComplete` is **unknown**, not death: the application may be busy.

**Continuity is decided before geometry.** A unique retained-identity match wins.
Publication withdrawal, liveness, ownership and geometry are the fallback
evidence, and geometry alone never groups two windows.

**No rule matching means a new window.** Continuity is not guessed; the candidate
goes down the ordinary spawn path.

**Give-ups are visible.** A fallback is traceable, and an identity search that
ends unresolved names the window ids in a warning instead of ending silently.

## Consequences

- `WindowIncarnation` stays the **surface generation**. Its consumers — the
  inventory identity sets, AX notification matching, focus-observation
  revalidation and geometry rounds — keep one semantics. Repointing it at the
  anchor hash would make inventory matching and every AX notification silently
  fail to match (the consumer table in the identity note §6.7).
- The retained chrome identity is a **separate** value used only for
  entity-continuity decisions and diagnostics.
- The glossary gains `Surface Generation` and `Retained Window Identity`
  ([CONTEXT.md](../CONTEXT.md)); the tracking contract gains the evidence ladder
  ([WINDOW_POLICY.md](../WINDOW_POLICY.md)).
- **An entity can outlive every native handle that identified it.** Continuity
  then rests on the recorded ownership and liveness evidence, so a stale entity
  is possible until the window server confirms the window is gone. This is
  accepted: the alternative is layout churn on a cosmetic change, and the
  give-up path warns.
- The rule generalizes to future identity sources (a document id, a page id): add
  it as a ladder layer, and never treat its disappearance as an entity end.

## Considered options

- **An identity-rule failure means a new window.** Rejected by explicit user
  decision. Every measured Finder tab-bar collapse destroys the anchor, so this
  would add a column and re-tab on a pure chrome change.
- **Repoint `WindowIncarnation` at the anchor hash.** Rejected: four consumer
  groups would stop matching (tracked windows re-spawned as new, all AX
  notifications unmatched, focus observations dropped, geometry rounds
  invalidated) for no gain, since continuity decisions do not need the surface
  semantics replaced.
- **Group by geometry when no unique rule matches.** Rejected: measured
  bit-identical frames for distinct surfaces; pinned by
  `same_frame_public_windows_are_never_automatically_grouped` and
  `simultaneous_public_roots_do_not_guess_a_geometry_replacement`
  (`src/tests/independent_windows.rs`).
- **Drop the entity when its source dies and re-adopt it from the next
  observation.** Rejected: same column and re-tab churn, plus focus and Bar
  flicker, and it loses the layout slot the user placed.
