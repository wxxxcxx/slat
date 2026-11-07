# 0041. Placement is one fact, and one writer states it

- Status: Accepted
- Date: 2026-10-28
- Implements A12 of
  [rule-redundancy-audit-2026-10-27](../reviews/rule-redundancy-audit-2026-10-27.md).
  It keeps every rule [0024](0024-tiling-eligibility-floating-and-deck-commands.md),
  [0031](0031-tiling-is-the-sticky-policy-owner.md),
  [0033](0033-focused-column-insertion.md),
  [0034](0034-click-intent-owns-reveal.md),
  [0036](0036-active-visible-space-gates-reveal.md) and
  [0040](0040-height-projection-membership.md) established: a demoted item stays
  outside the layout until an explicit retile, `Unknown` size is never read as
  unbounded, a new window still enters after the column that held focus, and
  click / confirmed-focus reveal is unchanged. It does not touch A13's two-stage
  `layout_decision` application, does not remove the Tiling or Tabs diagnostics,
  and does not change any window-insertion or restore rule.

## Context

`Floating` is the placement fact — "does this tracked window occupy a position in
its Space's layout strip" (`docs/CONTEXT.md`, Floating Window). ADR 0031 already
made `tiling_state::write_decision` the one writer of the *sticky policy* record
and of the compatibility bit beside it, and it named the remaining hole in its
own §3 and §4: ordinary floating entry points still wrote `Floating` themselves,
and each decided on its own whether to also edit the strip.

That hole had grown to eleven production write sites across five files:

| # | Entry | Location before this ADR | Also edited the strip? |
| --- | --- | --- | --- |
| 1 | user command `ToggleFloating` | `commands/targeted.rs` | no (observer did) |
| 2 | Lua `SetFloating` | `ecs/layout_ops.rs` | no (observer did) |
| 3 | spawn-time default | `ecs/triggers.rs::spawn_window_trigger` | not a member yet |
| 4 | defaults: `LayoutDecision::Defer` | `ecs/triggers.rs::apply_window_defaults` | no (observer did) |
| 5 | defaults: `LayoutDecision::Float` | `ecs/triggers.rs::apply_window_defaults` | no (observer did) |
| 6 | positions: `LayoutDecision::Defer` | `ecs/triggers.rs::apply_window_positions` | no |
| 7 | positions: `LayoutDecision::Float` | `ecs/triggers.rs::apply_window_positions` | **yes, immediately** |
| 8 | positions: tiled tail | `ecs/triggers.rs::apply_window_positions` | no |
| 9 | retile: capability defer | `ecs/triggers.rs::prepare_retile` | no |
| 10 | retile: capability float | `ecs/triggers.rs::prepare_retile` | no |
| 11 | sticky policy (4 branches) | `ecs/tiling_state.rs::write_decision` | no (demotion caller did) |

Two consequences were observable, not theoretical:

- **A floating window could stay a strip member.** Site 7 removed membership
  itself; sites 1, 2, 4, 5, 9 and 10 relied on `On<Add, Floating>`. A write that
  was not an insertion — `try_insert` on a window that already carried the
  marker — therefore ran no observer, and the membership edit was lost. Site 8
  had the mirror problem: membership was entered before the marker was removed,
  so a tiled window was briefly a strip member with the floating marker still on
  it.
- **"Insert the marker, remember the strip" was a rule each new entry had to
  rediscover.** The demotion caller (`tabs_runtime::demote_ineligible_items`)
  edited the strip itself and then asked the policy writer to state the marker;
  the retile path inserted members and relied on the *removal* observer to come
  back around. Nothing made a new entry point state both halves.

## Decision

### 1. A caller states a `PlacementDecision`, and one writer applies it

`src/ecs/placement.rs` owns the placement fact. Callers never write the marker
and the structure separately; they name what they know about *this* moment:

| `PlacementDecision` | Writes |
| --- | --- |
| `Float` | `Floating` present; the window leaves every strip; a queued `RetilePending` is retired (a retry that contradicts the just-stated placement would only fight it) |
| `Deferred { retry_at }` | `Floating` present; the window leaves every strip; `RetilePending(retry_at)` armed |
| `Tile` | `Floating` and `RetilePending` both cleared; the strip entry itself stays with `layout::enter_layout` |

None of the variants names a reason. The reason is already stated by whoever
decided — a rule or a capability (`LayoutDecision::Float(reason)`), the user (a
command), or tabs policy (the `Tiling` record) — and a second reason field beside
the fact would be a second representation of the same thing. `PlacementDecision`
is a write instruction, never stored, so it creates no resource and no marker.

### 2. The strip departure is part of the writer, and it is queued

`apply_placement` drops the item's members out of every strip that still holds
them, through one function (`leave_every_strip`). The edit is queued as a
command, not applied to a borrowed `LayoutStrip`, for one reason: the marker write
is queued too, so queueing both keeps the two halves of a decision visible to
readers in the same flush. Editing the strip immediately would recreate the
transient site 8 produced — a tiled window that is not a member — for every system
between the call and the flush.

The `On<Add, Floating>` observer keeps its own departure loop as the reaction to
the *fact*, which is what a test fixture inserting the marker directly still
relies on. It is not a second decision: it is the same consequence, and the
writer's queued edit makes it a no-op in the common case.

### 3. Entry keeps its structural owner

Entering a strip is a structural decision (ADR 0033): it reads the focus
coordinator to find the column that held focus before the window arrived. It
stays in `layout::enter_layout`, called by the two insertion paths
(`apply_window_positions` and the retile observer), exactly as before.
`PlacementDecision::Tile` only states that the window is a member — it clears the
placement and the latch — so an insertion path states its placement once and then
performs its own structural edit. That is a deliberate boundary, not an omission:
converging the remaining structural writers is A14, whose own recommendation is
that it comes *after* this writer exists.

One structural edit did move into the writer: the demotion
(`tabs_runtime::demote_ineligible_items`) no longer removes the item's members
itself. It hands the policy writer the members and the decision; the policy writer
writes the record and delegates the placement, and the placement writer leaves the
strips. The demotion's structural effect and its marker now land in one
transaction instead of two.

### 4. The sticky policy writer adapts instead of writing the bit

`tiling_state::write_decision` still owns the record, and each of its four
decisions delegates the placement half:

| `TilingDecision` | Record | Placement |
| --- | --- | --- |
| `Demote(tiling)` | insert | `Float` |
| `Diagnose(tiling)` | replace | `Float` |
| `Retile` | remove | `Tile` |
| `Refuse` | keep | `Float` |

The record is written **before** the placement. `window_floating_trigger` asks
`Has<Tiling>` to tell a policy demotion (which owns its own effect, so the
observer must not add a cosmetic pop-out) from an ordinary float, so a placement
written first would be read as an ordinary one.

### 5. Placement and sticky policy cannot form the forbidden combinations

`Floating` and `Tiling` are orthogonal facts, but two of their combinations are
impossible by construction and are now asserted:

- **floating and a strip member** — the writer leaves every strip when it states
  the marker, and it states it in the same flush.
- **a sticky record without the placement** — the only writer of the record
  writes the placement through the same decision.

A third combination — a member carrying `RetilePending` — is retired by `Tile`.

`apply_window_positions` also gained one gate: a window whose item carries a
`Tiling` record is never inserted into a strip. A demoted window that moves to
another Space re-runs its defaults on the new surface, and the defaults ask
`LayoutDecision`, which knows about rules and capabilities but not about tabs
policy; the gate preserves ADR 0024's answer ("tabs policy keeps it outside") for
that path instead of letting the two facts disagree for a frame.

### 6. What stays where it was

- `WindowVisibility` (minimize/hide) still removes the member and remembers the
  strip route; that is a visibility edit, not a placement edit.
- `ParkedTile` still keeps its strip membership.
- The retile transaction still owns `prepare_retile`'s order, the second
  `RetileWindow` invocation a marker removal triggers, and the insertion anchor.
- Focus and reveal keep their single writers (ADR 0034-0037); `apply_placement`
  performs no reveal and no focus request.
- A `FloatingFitRecovered` item stays floating until an explicit retile, and
  `prepare_retile` still refuses a retile while the record exists.

## Consequences

- `Floating` now has exactly one production writer. The count is checkable, not
  documented prose: `src/tests/placement.rs::the_placement_fact_has_one_production_writer`
  scans the tree and fails on any other file that writes the marker.
- Eleven entry points state one of three decisions, so a new entry point cannot
  forget the strip departure — the writer performs it.
- The demotion no longer edits the strip, which is one structural write fewer and
  one transaction more.
- `RetilePending` is now written only by the placement writer (armed by
  `Deferred`, retired by `Float` and `Tile`), except where the retile transaction
  itself observes it.
- Behaviour changes, all in the direction of the invariant:
  - an explicit float (`SetFloating`, a rule, a command) retires a queued retile
    instead of leaving a retry that would contradict it;
  - a demoted item is not transiently inserted into a strip when its defaults run
    again after a Space move.
- Cost: one more module and one more call indirection per placement write, plus
  a queued command for the strip departure instead of a direct borrow.
- Deliberately **not** done: A13's single application of `layout_decision`, A14's
  single structural-membership command surface, `Floating` as a derived query,
  and the Tiling/Tabs diagnostics.

## Verification

- `src/ecs/placement.rs` unit tests: each decision's component writes and strip
  edits, an item written member-by-member, and a despawned member not stopping
  the rest of its item.
- `src/ecs/tiling_state.rs` unit tests: the four sticky decisions still state the
  record and the placement together through the delegating writer.
- `src/tests/placement.rs`: one test per entry (command, config rule, capability
  refusal, spawn default, tabs demotion, accepted retile, deferred retile,
  Space move, minimize/restore), the negative fixture (an ordinary window never
  becomes floating), the four-decision record/placement pairing, the runtime-wide
  allowed-combination scan, and the one-writer source scan.
- `cargo test --workspace` passes (2035 tests in this crate, 142 in the member
  crates), including the existing
  `src/tests/window_policy.rs`, `src/tests/floating_windows.rs`,
  `src/tests/tiling.rs`, `src/tests/native_tabs.rs`, `src/tests/stacking.rs`,
  `src/tests/height_membership.rs`, and `src/tests/participation.rs` fixtures.
