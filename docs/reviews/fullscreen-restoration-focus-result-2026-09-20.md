# Fullscreen restoration focus continuity — result

Date: 2026-09-20
Owner: OMP (focus scope)
Dispatch: `ctx_7a57a8af291d`, task `task_67e7889eaadc`
Baseline: `/tmp/spool-admission-motion-baseline/files`
Plan: [window-admission-order-focus-motion-plan-2026-09-20.md](window-admission-order-focus-motion-plan-2026-09-20.md)

## Scope

This report covers **focus continuity only** (plan requirement 2). Motion
(requirement 3) is owned by the parallel animation worker `ctx_a5168d094bee`;
insertion/order (requirement 1) reverted to "preserve" per user steering. No
desktop/daemon operations were performed by this worker.

## Defect

On native fullscreen-to-windowed restoration the restored window did **not** own
focus. `restore_focus_on_space_activation` (`src/ecs/workspace.rs`) fell back to
the activating Space's remembered focus whenever the coordinator had no
requested entity and no eligible confirmed entity. Immediately after a
fullscreen exit the coordinator has not yet folded in the native focus
observation, so the remembered focus was still the *source* Space's old window —
and requesting it took focus away from the window macOS had already focused.

Raw red trace (`RUST_LOG=spool=debug`, 3 windows, window 1 focused before entry,
window 0 fullscreen then exits):

```
window 0 (62v0) focused                      <- entry; macOS focus
Space destruction pending workspace_id=102 entity=61v0
restoring the Space's previous focus workspace_id=2 entity=63v0   <- stale
window 1 (63v0) focused
frame0..3 native_focus=[1] marker=[63v0] requested=None confirmed=Some(63v0)
```

Red assertion: `no stale source-Space window may be focused on restore, got [1]`.

## Change

`src/ecs/workspace.rs` only. The restoration decision now consults **real native
focus** through a three-state classifier, `native_focus_outcome`, replacing the
unconditional remembered-focus fallback:

| Outcome | Condition | Action |
|---|---|---|
| `Member(window)` | native membership read succeeded, lists the focused WID, and the entity is the queried frontmost application's own tracked, visible window | continuity already satisfied — no request |
| `Elsewhere` | membership read succeeded and positively does **not** list the focused WID | remembered focus is a legitimate fallback — restoration runs |
| `Unknown` | AX focus read failed, membership read failed, WID untracked/unavailable, or not owned by the queried frontmost app | decline restoration — unknown is not evidence focus left the Space |

Ordering is deliberate: the **native membership fact is classified first**, so a
window that is a native member stays protected even before layout admission has
put it in the strip. Layout/strip containment is deliberately *not* used — during
the transition the returning window is not yet in the activating Space's strip,
so a projected containment test reports a false negative and lets stale history
win.

This reads native state (`Application::is_frontmost`, `focused_window_id`,
`windows_in_workspace`) and never fabricates a confirmation. The frontmost app is
bound by entity: `windows.find(id)` is only a lookup, and the returned window
must have `get_parent(entity) == queried app entity`. No retry timer, no new
identity predicate, no weakened native identity protection.

The existing early return on `snapshot.requested_entity()` (newer explicit
intent) is preserved unchanged.

## Tests

Three actual-callsite regressions in `src/tests/interaction.rs`. Each was
validated by neutering the specific arm and confirming it fails:

| Test | Neutered arm | Failure |
|---|---|---|
| `fullscreen_restoration_keeps_focus_on_the_restored_window` | `Member` | `got [1]` |
| `unreadable_native_focus_does_not_restore_stale_space_focus` | `Unknown` (AX read failure) | `got [1]` |
| `failed_membership_read_does_not_restore_stale_space_focus` | `Unknown` (membership failure) | admits stale intent |

The first test models the native fact (`update_app(focused_window_id = …)`)
separately from the focus notification, per review, so delivery ordering cannot
mask the race. It also asserts the ECS entity and native incarnation are
preserved across entry/exit and that the restored window has exactly one strip
membership.

Note on the third test: it first passed for the wrong reason. A failing
membership query also blocks activation downstream, so the native focus-request
log was empty in *both* variants and the assertion was vacuous. It now asserts
the admitted focus **intent** (`FocusCoordinator::snapshot().requested_entity()`),
which is where a stale restoration actually steals focus, and does discriminate.

### Removed, not shipped

A newer-explicit-intent regression was written twice and **deleted both times**
because neither discriminated: in that setup `restoration_entity` returned `None`
or the `ActiveWorkspaceMarker` observer never fired, so nothing exercised the
guard. The guard itself is pre-existing and unchanged; no failing evidence was
found that it is load-bearing on this path, so it is not claimed as verified.

## Checks

| Check | Result |
|---|---|
| `cargo fmt` | clean |
| `cargo test -p spool` | 1210 passed, 0 failed, 2 ignored |
| focus-filtered suite | 166 passed, 0 failed |
| `cargo clippy -p spool --tests` | only pre-existing `events.rs` doc_markdown; two `too_many_lines` in sibling-owned `window_frame.rs` |
| leftover debug/probe code | none |

Ordinary fallback preserved: `returning_to_a_space_focuses_its_previous_window`
passes, so normal Space switching still restores remembered focus.
`explicit_new_window_index_overrides_focus_anchor` and the focus-anchored
insertion tests are untouched — the intermediate append change was reverted and
its task-owned test deleted.

## Verified vs unverified

**Verified**
- Restored window owns focus after native fullscreen exit, with native focus
  authority respected and no stale source-Space request (unit, discriminating).
- AX read failure and membership read failure both classify as unknown and do
  **not** restore stale Space focus (unit, discriminating).
- Entity and native incarnation preserved across entry/exit; single strip
  membership (unit).
- Ordinary Space-switch restoration still works; 166 focus tests green.

**Unverified**
- Live/native desktop behaviour: no desktop slot was granted. Per root
  (`msg_c29520997f56` / ask reply), the combined live check is owned by the
  parallel animation worker `ctx_a5168d094bee` after the root build; no GUI run,
  no daemon restart and no native fixture evidence exists for this change from
  this worker. The reported user-visible symptom is fixed in unit evidence only.
- Newer explicit user intent during delayed admission: guard preserved but not
  provable with a discriminating test on this path.
- Motion continuity is out of scope here and is covered by the sibling worker.

Delta vs baseline (whole tree, including parallel worker files at freeze time):
`src/ecs/workspace.rs`, `src/tests/interaction.rs` (this focus scope);
`src/ecs/window_frame.rs`, `src/tests/mocks.rs` (sibling animation worker).
`interaction.rs` also carries pre-existing baseline content.

No commit, no merge.
