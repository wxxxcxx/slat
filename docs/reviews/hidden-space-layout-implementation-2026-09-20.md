# Hidden-Space layout convergence: implementation result

Date: 2026-09-20
Scope: invisible-Space layout convergence, current checkout `f657562`
Baseline for delta: `/tmp/spool-hidden-layout-baseline-20260920` (verified
byte-identical to the checkout at start; no drift in either direction)

## Outcome

A layout change to a Native Space the user is not looking at now reaches that
Space's windows. Entering native fullscreen removes the window from the source
strip, the survivors close the gap, and that frame is committed to the source
Space's remaining windows while the source Space stays off screen — without
activating the Space, moving focus, animating imperatively, or sleeping.

The effect layer no longer requires the Space to be *visible*. It requires the
Space to be *owned*: the strip's own parent display must be connected and must
be the one display whose inventory lists that Space. That is strictly a
topology fact and says nothing about which Space the display is showing, so a
hidden Space is ordinary rather than exceptional, while unknown and detached
ownership still refuse.

Status, stated precisely:

- **Implemented and covered**: the commit gate uses positively known, unique,
  display-attached ownership; unknown (unreadable inventory) and ambiguous
  (two displays list the Space) ownership both withhold. All four cases are
  covered by ECS regressions that fail on the pre-fix code or on a weakened
  guard (falsification table below).
- **Not verified live**: no GUI run was performed. This dispatch is explicitly
  forbidden from live GUI verification and user-layout mutation; the
  coordinator owns real acceptance. Every claim here is from the mock
  `WindowManager` and scheduled systems.
- **Probe-consistent**: the native probe recorded in
  [hidden-space-layout-native-write-test-2026-09-20.md](hidden-space-layout-native-write-test-2026-09-20.md)
  showed a retained AX reference accepting position and size writes while its
  Space was invisible. That is the hardware precondition this change relies on.

## Root cause

`commit_window_frames` (`src/ecs/systems.rs`) withheld any coordinated native
write unless `topology.visible_display_for_space(strip.id()).is_some()`.

That predicate is true only when the Space is the one its display is *currently
showing* (`src/ecs/topology.rs:196`). Entering native fullscreen moves the
window to its own fullscreen Space and makes that Space the visible one, so the
source Space immediately stops satisfying it. The source strip then lost its
column (`reconcile_fullscreen_spaces`, `src/ecs/workspace.rs:194`), the
survivors' desired frames were re-derived correctly, and the committer refused
to write them — indefinitely, because nothing about the state changed and
re-armed the attempt.

The layers were already correctly separated for the reported scenario:

| Layer | Behaviour at the gate | Verdict |
|---|---|---|
| Membership | `reconcile_fullscreen_spaces` removes the member from the source strip via `LayoutStrip::remove` | correct, visibility-blind |
| Projection | `Changed<LayoutStrip>` → `layout_strip_changed` → `position_layout_windows` → `set_desired_frame` writes the closed-gap `DesiredWindowFrame` | correct, visibility-blind |
| Commit | `coordinated` gate refuses the write | **the defect** |

Measured on the red run: after fullscreen entry the survivor's
`DesiredWindowFrame` had already converged to the closed-gap frame
`IRect(0, 20, 400, 768)` while `actual_window_frame` stayed at
`IRect(400, 20, 800, 768)`. State was right; only the physical commit was
withheld. This confirms the review's judgement that the guard at
`src/ecs/systems.rs:1800` was "an effects gate, not proof that retained layout
state admission is visibility-bound".

Also confirmed: `Has<WindowVisibility>` in the same query is the per-window
`Minimized`/`Hidden` marker (`src/ecs.rs:497`), a different axis from Space
visibility. It was not touched.

### Retained manager reference path

Verified in source: `WindowOS.ax_element` is a `CFRetained<AXUIWrapper>`
assigned once when the window entity is created and never re-resolved
(`src/manager/windows.rs`, `from_element`). `WindowApi::write_ax_frame` therefore
writes through the reference retained from when the window was visible, which is
exactly the path the native probe exercised. No re-enumeration is involved, so
the change does not depend on any capture or discovery change.

## Change

### `src/ecs/topology.rs`

Added `attached_display_for_space`, and factored the single-owner search that
`visible_display_for_space` already performed into a shared private
`unique_display_for_space`. `visible_display_for_space` is unchanged in meaning
(it is still the right question for commands that mean "put this where I can see
it") and now composes visibility on top of the shared owner lookup.

```rust
pub(crate) fn attached_display_for_space(&self, space_id: WorkspaceId) -> Option<u32> {
    if !self.is_complete() {
        return None;
    }
    self.unique_display_for_space(space_id).map(|(display, _)| display.id())
}
```

`is_complete()` is retained, so an incomplete inventory answers `None` —
unknown ownership — rather than a guess.

### `src/ecs/systems.rs`

The `coordinated` gate asks for ownership bound to the strip's own parent
display instead of visibility:

```rust
if invisible
    || !layout_strips.iter().any(|(strip, child)| {
        strip.contains(entity)
            && !strip.projection_is_blocked()
            && !participants.height_blocked(strip)
            && displays.get(child.parent()).is_ok_and(|(display, _)| {
                topology.attached_display_for_space(strip.id()) == Some(display.id())
            })
    })
{
    // unchanged: finish_frame_attempt(.., false) + WindowFrameCommitSuspended
}
```

The suspension body, the projection/height blockers, the `Has<WindowVisibility>`
check, the fullscreen/inactive-tab/transfer/default/interactive gates, and the
`WindowFrameCommitSuspended` re-arm path are all untouched. Nothing activates a
Space, focuses a window, animates imperatively, or sleeps; the write goes through
the ordinary `write_presented_frame` → `Window::set_frame` path.

The `displays.get(child.parent())` conjunct is what binds ownership to *this*
strip's display rather than any display. It is deliberately redundant with the
uniqueness check on the current construction, where a strip's parent display is
the display that lists its Space; it is kept as an explicit statement of the
invariant rather than an inferred one.

## Tests

`src/tests/hidden_space_layout.rs` (new, registered in `src/tests.rs`), four
tests:

| Test | Asserts | Discriminates |
|---|---|---|
| `hidden_source_space_still_commits_the_closed_gap` | member leaves the source strip; survivor stays tiled in the source Space; `DesiredWindowFrame` is the closed-gap frame; `actual_window_frame` equals it | **red on baseline** (this is the reported defect) |
| `pending_hidden_layout_write_lands_when_ownership_is_known` | a retained `SetWidth` on the invisible Space is admitted as `WidthIntent::Absolute(900.0)`, changes the derived frame, and reaches the native surface | control: proves the stimulus really realizes, so the negatives cannot pass vacuously |
| `unreadable_display_ownership_does_not_commit_hidden_layout` | with the display's Space inventory unreadable, the same admitted edit changes `DesiredWindowFrame` but no native write happens and no attempt is admitted | **red when the ownership guard is deleted** |
| `ambiguously_owned_space_does_not_commit_hidden_layout` | with a second connected display also listing the source Space, the entry-time gap close stays in retained state and no write or attempt happens; the strip survives | **red when uniqueness is dropped** (uses a non-unique "any display lists it" check) |

Both negatives use a real pending write, not an already-converged state: they
assert the stimulus was accepted (`WidthIntent::Absolute(900.0)`,
`source_column_width`) and that `DesiredWindowFrame` actually changed before
asserting the native surface did not. An earlier draft asserted only "no native
write" after convergence, which passed vacuously — corrected, and the
correction is why the third test now fails under a weakened guard.

Falsification evidence (guard deliberately mutated, then reverted):

| Mutation | Result |
|---|---|
| ownership conjunct removed entirely | `unreadable_...` FAILED — writes landed at 900 while the inventory was unreadable |
| uniqueness dropped (`ANY display lists the Space`) | `ambiguously_...` FAILED — writes landed although two displays claimed the Space |

Raw red output for the reported defect, unmodified production code:

```
test tests::hidden_space_layout::hidden_source_space_still_commits_the_closed_gap ... FAILED
assertion `left == right` failed: the closed-gap frame must be committed while the owning Space is invisible
  left: IRect { min: IVec2(400, 20), max: IVec2(800, 768) }
 right: IRect { min: IVec2(0, 20), max: IVec2(400, 768) }
```

### Superseded tests updated

Two existing tests pinned the limitation itself, not desired behaviour. Their
real contract — a retained edit on an unseen Space is admitted, only the latest
intent matters, and no focus or Space activation happens — is preserved and
strengthened; only the "and therefore no native effect" half was replaced by
"and it is realized on the Space's own window".

- `src/tests/column_intent.rs`:
  `background_latest_intent_is_admitted_without_native_effects_or_focus` →
  `background_latest_intent_realizes_without_activating_the_space_or_focus`
- `src/tests/height_intent.rs`:
  `background_stack_and_last_item_height_realize_only_latest_intent` (kept name;
  body now asserts realization on the invisible Space plus no focus/activation)

`infeasible_stack_blocks_old_frames_without_deleting_members` still passes
unchanged: a blocked projection must still withhold writes, and that gate was
not touched.

## Checks

| Check | Command | Result |
|---|---|---|
| Format | `cargo fmt --all --check` | clean |
| Tests | `cargo test -p spool` | **1216 passed, 0 failed, 2 ignored** (baseline 1214 + 1 net new module test, minus 1 renamed) |
| Lints | `cargo clippy -p spool --tests` | 1 warning, pre-existing and unrelated: `src/events.rs:36` doc-markdown (`WindowServer` missing backticks) |

No `--test-threads=1`, no `cargo clean`, no commit, no daemon restart.

## Limitations

- **No live evidence from this dispatch.** All results are from the mock
  `WindowManager` and scheduled systems. The claim "a real window in a real
  invisible Space now receives the gap-closing frame" rests on the separate
  native probe plus this change; it is not independently demonstrated here.
- **Persistence after returning is not addressed.** The probe already recorded a
  case where the first post-return read did not match the written rectangle and
  attributed it to no specific writer. This change neither causes nor fixes
  that; whether macOS preserves a hidden-Space write across the return is open
  and belongs to coordinator acceptance.
- **The `space_held_by_no_connected_display` case is not covered as its own
  test.** Constructing it produced a source strip whose member no longer had an
  owner at all, so the stimulus was refused by command admission before reaching
  the guard — a vacuous test. The ambiguous-ownership test covers the same guard
  conjunct with a real pending write instead. The detached case is therefore
  argued from the guard's structure (`is_complete()` plus unique owner), not
  from an independent test.
- **The parent-display conjunct is not independently falsifiable** on the
  current construction: a strip's parent display is exactly the display that
  lists its Space, so a mutation that makes the two disagree also makes the
  Space unowned and is caught by the uniqueness half. It is retained as an
  explicit invariant, and its independent coverage would require a construction
  where a strip is parented to a display that does not list its Space, which
  `spawn_layout_strip` never produces.
- **Command-admission visibility gates were left in place.** `layout_edit.rs`,
  `tiled_visibility.rs`, and the `admission.rs` visible-Space helpers still
  require visibility for their own operations (directional/display-edge moves,
  native operations). Only the frame-commit effect gate was changed. Those paths
  are a separate slice of ADR 0006's separation and were out of scope here.
- **`WindowFrameCommitSuspended` semantics are unchanged.** The gate still
  suspends rather than retries immediately; convergence for a genuinely blocked
  case still depends on the existing bounded reconciliation.

## Files

- `src/ecs/systems.rs` — commit gate: ownership instead of visibility
- `src/ecs/topology.rs` — `attached_display_for_space`, shared
  `unique_display_for_space`
- `src/tests/hidden_space_layout.rs` — new regression module (4 tests)
- `src/tests.rs` — module registration
- `src/tests/column_intent.rs` — superseded expectation replaced
- `src/tests/height_intent.rs` — superseded expectation replaced
- `docs/ARCHITECTURE.md`, `docs/NATIVE_INSPECTION.md`, `docs/CONTEXT.md` — the
  temporary-boundary text now reflects that the *effect* gate no longer requires
  visibility, while command admission still does
