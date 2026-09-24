# Native-tab hidden neighbor: availability root cause and minimal qualification

Date: 2026-09-20. Author: dispatched worker (`ctx_94e0492ad922`).
Baseline: `/tmp/spool-presentation-baseline-20260920` (task-start dirty snapshot), not HEAD.
Candidate under review: SHA256 `7a46566f…8fb2b`, PID 29725 — source frozen by root.

## Verdict

**Cause proven, correction implemented, targeted tests green; subsequent hardware acceptance passed.**
The worker handoff below predates the final build. The coordinator accepted candidate 2
(`6cbf83aa…3172c`), including hidden-Space reflow and restored focus; see the
[final acceptance](native-tab-presentation-acceptance-2026-09-20.md).
The failure is a **preexisting classification gap**, not a regression introduced by the
native-tab presentation work: an AX enumeration that *succeeds* but omits a window is
treated as a departure for that window regardless of whether its own Space is being shown.

## 1. Exact root cause

`audit_application_windows` classifies each tracked window by
`(observed_key == Some(key), surface_present)`. The live condition is:

- `surface_present = true` — CoreGraphics (`window_owners_in_session`) lists the surface, so
  `LifecycleAudit::contains_window` is true;
- `observed_key = None` — the **complete** AX `AXWindows` read omits the element;
- `inventory.complete = true` — no element was unreadable, so this is not the
  "incomplete snapshot" case that deliberately fails open.

That lands on the `(false, true)` arm:

```rust
(false, true) => {
    audit.ax_absent.insert(entity);
    request_suspension(audit, entity, unavailable.as_deref(), false);
}
```

`surface_absent = false`, so `WindowUnavailable` is created `Provisional { bounded: false }`:
no slot expiry, but **native operations are prohibited**. `available=false` in the `space`
report is exactly this component (`"available": !unavailable`), and the commit gate
(`commit_window_frames`) withholds every write while `unavailable` holds —
`WindowFrameCommitSuspended`, no native write. That is the observed
"neighbor native x878 unchanged, Spool marks available=false".

The existing post-audit seam `exclude_nonpresented_surfaces` was **not** the suspender here.
Its rule only ever tightens a Space the display is *currently showing*
(`visible_display_for_space(space).is_some()`), and the neighbor's Space 1 was hidden, so it
`continue`d. The suspension already existed; nothing released it.

Why the hidden case is a false negative: while the source Space is hidden, macOS drops the
sibling surface from the app's `AXWindows` list even though the read succeeds, the window is
still on CoreGraphics, and its retained AX root still answers `AXPosition`/`AXSize`.

### Evidence

`coordinator/ghostty-hidden-diagnostic/` (same binary, root-owned run):

| Stage | neighbor CG | neighbor AX | Spool `available` | native membership |
|---|---|---|---|---|
| before | x=-841 onscreen=1 | present | true | Space1 |
| hidden | x=0 onscreen=0 | **absent** | **false** | Space1 |
| hidden-late (~8 s) | x=0 onscreen=0 | **absent** | **false** | Space1 |
| restored | x=-841 onscreen=1 | present | true | Space1 |

`compact.json` shows `native_record_sources` `["ax","cg"]` before/restored and `["cg"]`
only while hidden. `samples.jsonl` head records both targets bound with
`axwindows_rc=0`, `bound_rc=0` **before** entry; over the hidden phase the neighbor's
`position_rc`/`size_rc` stay `ok` and agree with CoreGraphics (811/867 samples), confirming
the retained handle stayed readable. In `ghostty-final-fullscreen/` the same shape appears
at `hidden.json` (10:06:53.149, 2 s after visibility false) with the first `frame_commit`
for window 80897 only at exit (10:06:54.185). Same-app siblings were the discriminator:
prior hidden-Space acceptance used different PIDs and never produced a same-app AX omission.

## 2. Correction

One branch added in `exclude_nonpresented_surfaces` (the seam root named), placed after
`unique_space` and before the visible-only presentation-list rule. `audit.ax_absent` is the
set the `(false, true)` arm populated, so the seam sees exactly the affected windows.

It qualifies the omission only when **all** of these hold:

1. `!topology.is_fullscreen(space)` — a fullscreen Space is not an ordinary hidden Space;
2. `topology.attached_display_for_space(space)` is `Some(display_id)` — exactly one connected
   display owns the Space (unknown/ambiguous owner rejected);
3. `topology.visible_space(display_id).is_some_and(|visible| visible != space)` — a
   *positively known different* visible Space. Unknown visibility is **not** hidden;
4. the owning `LayoutStrip` for that Space actually contains the entity;
5. `window.is_presenting().unwrap_or(false)` — the existing retained-control-target safety
   API still names this window, so a write reaches the window this entity stands for.

On success it removes only that entity's pending `Suspend`, inserts `audit.confirmed`, and
enqueues `Resume` when a hold already existed. Nothing else changes: no visibility bypass,
no new identity predicate, no geometry/title/app-name matching, no timer, no AX re-read.

Preserved: the visible-Space presentation-list rule; the incomplete-inventory fail-open;
retirement deferral; ADR 0013 single-Space-event identity (this touches availability only,
never identity); all native write safety.

## 3. Tests

Added `hidden_ax_omission_still_writes` plus four negatives in
`src/tests/hidden_space_layout.rs`; no production-test helper was changed (an initially
proposed mock field was reverted as unnecessary).

Fixture correction worth recording: the first draft used
`omit_window_from_application_inventory`, which **also** sets `complete=false`
(`src/tests/mocks.rs`) and therefore exercises the benign fail-open arm. It produced a
misleading red. The live-shaped reproduction is
`update_window(1, |w| w.published = false)`: the window leaves `identities`/`candidates`
while `complete` stays true, and the CoreGraphics inventory is untouched. A pure gap close
is measured with `position_write_attempts`/`frame_write_log`, not `frame_write_attempts`,
which counts `set_frame` only.

| Test | Before fix | After fix |
|---|---|---|
| `hidden_ax_omission_still_writes` (positive) | **red**: native x stayed 400, `held=true`, 0 writes | green: native == desired, reposition increased, no `WindowUnavailable`, no focus/Space intents |
| `unknown_space_visibility_does_not_qualify_ax_omission` | green (vacuous) | green; **mutating guard 3 to `map_or(true)` makes it fail** |
| `ambiguous_space_membership_does_not_qualify_ax_omission` | green | green |
| `an_unsafe_control_target_does_not_qualify_ax_omission` | green | green |
| `visible_space_omission_stays_suspended` | green | green |

Each negative drives a real pending write (`widen_source_column` after the hidden
transition, matching the existing ownership negatives) and asserts the actual native frame
and write count are unchanged, so it cannot pass on already-converged state.

- `cargo test -p spool -- hidden_space_layout:: presentation_hold::` → 21 passed, 0 failed.
- `cargo test -p spool` → 1273 passed, 2 ignored, 0 failed (run at the pre-guard revision;
  after the added guards only the two targeted modules were re-run, both green).
- `cargo fmt --check` clean.

### Honest limitation

Guard 4 (owning strip contains the entity) is **defense-in-depth, not independently
proven**: removing it did not make any negative test fail, because each negative is already
rejected by guard 2 or 5. It is retained deliberately; it should be read as an unproven
belt-and-braces condition, not as a tested discriminator. Guards 2, 3, 5 are exercised.

## 4. Residual risk

- Hidden↔visible transitions that race a Space switch are not covered by these tests; the
  guard requires a *known* different visible Space, so a mid-switch sample with unknown
  visibility stays suspended (conservative).
- The qualification resumes native operations for a window whose AX enumeration is
  genuinely broken while its retention contradicts that (a live CG surface on an attached
  hidden Space with a resolvable control target). Such a window would have been parked
  permanently; it now reflows. It is still retired by the ordinary rules if CoreGraphics
  drops the surface.
- Hardware acceptance (the same-app Ghostty fullscreen scenario) is root's; this report
  makes no live claim beyond the pre-fix evidence above.
