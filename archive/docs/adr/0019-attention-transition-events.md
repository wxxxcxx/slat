# Attention transitions are raw events; settling is the subscriber's job

Status: accepted, 2026-10-17. The Bar's focus reveal consumes
`AttentionTransition` events from `src/ecs/attention.rs` through a generic
`SettleGate` instead of diffing snapshots.

## Context

The Bar revealed on every focus-signature change it diffed out of its own
snapshot. Clicking a menu-bar menu flaps focus away and back within
milliseconds, and each leg of the flap looked like a real switch, so the pill
popped over the very menu being used — worse the wider the pill.

Two fixes were on the table: teach the Bar snapshot-diff to wait (a settle
delay with a round-trip anchor), or publish state changes as events and let
subscribers filter. The delay is needed either way — no event source can tell
a 200ms round trip from a switch except by waiting — so the question was only
where the waiting lives.

## Decision

**The core publishes every confirmed attention change raw, with old and new
state; settling lives with the subscriber.**

- One event, whole state: `AttentionTransition { display, old, new }` where
  `Attention = (space, window)` per display. Window identity is the stable
  entity, never the native id a handover rebinds, so a surface swap without a
  user-visible switch emits nothing. A single coherent transition replaces the
  Focus/Space event pair that never was: one cause, one event, no ordering to
  correlate.
- The emitter (`emit_attention_transitions`, ahead of the Bar in PostUpdate)
  diffs per display against its own tracker, seeds baselines silently, and
  pushes into `AttentionInbox` — a dedicated resource, not a two-frame
  message, so gated consumers (the Bar's snapshot update runs only when dirty)
  can never lose a transition to expiry. The drain system feeds the Bar
  unconditionally every frame, mirroring `BarRequests` in reverse.
- `SettleGate<S>` is a generic utility, not a shared instance: feed any state
  stream, configure the delay, `poll` hands a settled newcomer back once. The
  Bar configures 350ms; a logger reads the inbox raw and configures nothing.
- The Bar's reveal is now event-fed: gate fires → expand → the shared 3s hide
  countdown. Snapshot diffing, the pending anchor, and the visit/strip-summon
  flags are gone; the countdown subsumes the anti-flap logic they carried.

## Consequences

- Menu-click flaps publish twice (away and back) and the Bar's gate swallows
  both: net-zero at the deadline reveals nothing. A menu held open past the
  delay with focus settled elsewhere still reveals — accepted residual, rare
  and central-pill shaped.
- Future listeners (Lua `spool.on`, overlays, diagnostics) read the same inbox
  and pick their own settle policy instead of each diffing snapshots.
- Behavioural tests cover emission (space switch, confirmed window change,
  startup silence, steady-state silence), the gate (delay, round trip, churn,
  cancel), and the Bar wiring (settle reveals, flap cancels, option/autohide
  gates, countdown hide).
