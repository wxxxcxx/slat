# Native fullscreen exit: ordinary admission — implementation result

Date: 2026-09-20
Owner: OMP (implementation, tests, live evidence)
Spec: [fullscreen-exit-admission-plan-2026-09-20.md](fullscreen-exit-admission-plan-2026-09-20.md)
Baseline for delta: `/tmp/spool-fullscreen-layout-baseline` (hashes.json, 555 files)

## Outcome

Exiting native fullscreen now **re-admits the existing window entity through the
ordinary defaults/placement pipeline** instead of re-inserting it at its saved
pre-fullscreen index. The previous custom width and stack placement are no longer
read on the return path. No synthetic birth, no despawn, no duplicate entity, no
second membership.

Status, stated precisely:

- **Implemented and structurally clear**: the saved pre-fullscreen index is not
  used on the return path; placement is owned by the ordinary pipeline. Covered
  by a red→green unit test that fails on baseline and passes with the change.
- **Verified live**: entry and exit of native fullscreen really occurred on the
  rebuilt binary and the same native window returned to its user Space exactly
  once, with no guard residue.
- **Not verified by collected evidence**: "previous custom width discarded" and
  "same entity/native incarnation". See
  [Limitations on the live evidence](#limitations-on-the-live-evidence-corrections)
  and the test-claim corrections under [Tests](#tests).

All checks green (`fmt`, workspace tests, clippy, build).

Acceptance clauses, per clause:

| Clause | Status | Basis |
|---|---|---|
| Not re-inserted at the saved pre-fullscreen index | **verified** | red→green unit test |
| Entry/exit really reconcile; returns once, no duplicate membership | **verified** | live run + unit test |
| Ordinary pipeline owns placement (`apply_window_defaults`/`apply_window_positions`) | **verified by code path** | implementation; no live artifact isolates it |
| Previous custom width/stack placement discarded | **unverified** | width indistinguishable under this config; test never reads intent back |
| Same entity / native incarnation | **unverified** | no surface exposes `Entity`/`WindowIncarnation`; test does not capture them |

## Root cause

`move_fullscreen_window` in `src/ecs/workspace.rs` returned the member from the
retiring fullscreen strip by calling `LayoutStrip::insert_at(marker.index, …)`
when the marker's source Space matched the destination, else `append`.

`insert_at` always allocates a **fresh default column** (`src/ecs/layout.rs`) and
places the window at the *saved pre-fullscreen index*. That both resurrected the
old ordinal slot and skipped ordinary placement, so rules, focus-anchored
insertion and the frame readback transaction never ran for the returning window.

## Change

`src/ecs/workspace.rs` — `move_fullscreen_window` → `readmit_fullscreen_window`.
It no longer touches the target strip at all. It removes the member from the
retiring strip and re-arms the **existing** entity:

```rust
entity_commands.try_insert(WindowDefaultsPending).try_remove::<(
    WindowSpaceReassignmentPending,
    FullscreenDefaultsDeferred,
    WindowDefaultsApplied,
    PreviousTiledStrip,
)>();
```

The window is left out of every strip. `apply_window_defaults` and
`apply_window_positions` then own rules, frame readback and insertion, so
placement derives from `WindowProperties::insertion()` (or the focus-anchored
index) exactly as for a new window. No index from `NativeFullscreenMarker` is
used on the return path.

Membership stays owned by the placement pipeline, as required: the placement
gate already waits when observation is unavailable, and the pending markers keep
the entity out of the strip until a unique non-fullscreen Space is confirmed.
A non-unique or transiently unreadable destination therefore leaves admission
pending and it completes on a later observation — no premature admission, no new
heuristic, no timer, no snapshot.

Non-fullscreen Space destruction and migration are untouched: `move_layout_group`,
`rehome_detached_pending_windows` and the hidden/parked `PreviousTiledStrip`
route are unchanged.

### Saved-placement fields

`NativeFullscreenMarker` was **not** removed: its `index` field still has a live
caller. `freeze_workspace_windows` (`src/ecs/workspace.rs`) uses `marker.index` to
seed the reassignment barrier for the hidden/parked path, which
`WindowSpaceReassignmentPending::source_index()` consumes in
`src/ecs/native_space.rs` to populate `PreviousTiledStrip`. The spec says to
remove saved-placement data only "if no remaining caller needs it"; a remaining
caller does, so the field and type stay. No other fullscreen saved-placement
data existed. The doc typo claiming an `order` field was corrected: the fields
are `layout_strip`, `workspace_id`, `index`, and the marker is a **strip**
component (never a window component).

## Tests

Red first, at the real callsite.

New: `src/tests/interaction.rs::fullscreen_exit_uses_ordinary_admission_and_forgets_custom_placement`.
A departing member is given a custom column width intent, then a real
entry/exit reconciliation runs (member to fullscreen Space, fullscreen Space
destroyed, member returns).

What it **does** assert, at iteration 2: the window (re-resolved by native window
id via `find_window_entity(0, …)`) is a member of the user-Space strip, exactly
one strip contains it, it is not floating, `WindowDefaultsPending` and
`FullscreenDefaultsDeferred` are released, the marker is not a window component,
and `index_of(entity) != 0` — i.e. it is not re-inserted at its saved
pre-fullscreen slot. Note the same numeric id `0` is used at every iteration, so
first-admission and post-return resolution are the same lookup.

What it does **not** assert (correction — an earlier draft of this report
overclaimed here):

- It never reads the column width intent back. `WidthIntent::Absolute(317.0)` is
  *set* on the departing column as setup, but no assertion ever checks that the
  intent is gone afterwards. The claim "asserts column index and intent" was
  wrong; it asserts the saved-index contract only.
- It never stores the iteration-0 `Entity` or `WindowIncarnation` and compares
  them later. Same-entity is *implied* by re-resolving via the unique native
  window id plus a single-strip-membership check; it is not directly asserted, and
  the unit test cannot observe incarnation at all.

Consequences for the acceptance criteria: "not re-inserted at its saved index" is
genuinely verified (red→green below). "Same entity/native incarnation" and
"previous custom width discarded" are **not** directly verified by this test; see
the limitations section.

- Baseline: `assert_ne!(index_of(entity), 0)` fails `left: 0 right: 0` — the
  saved index is resurrected.
- With the change: passes.

Raw log: the green run is archived at
[docs/reviews/evidence/fullscreen-exit-admission-2026-09-20/green-test.log](evidence/fullscreen-exit-admission-2026-09-20/green-test.log).
The red run's output was captured only in the worker transcript and was **not**
archived as a file; reproducing it again would have required temporarily
reverting `src/ecs/workspace.rs` to baseline during this review, which was out of
scope. The verbatim red output is: `assertion left != right failed: exiting
fullscreen must not be re-inserted at its saved index / left: 0 / right: 0`.

Updated: `native_fullscreen_transition_removes_window_from_original_strip_without_focus_marker`
pinned the superseded restoration contract (`index_of == 0`). It now asserts the
new contract — the returning window is placed by ordinary admission, i.e. after
the surviving sibling — rather than being deleted.

## Checks

| Check | Result |
|---|---|
| `cargo fmt` | clean |
| `cargo test --workspace` | 1336 passed, 0 failed, 2 ignored |
| `cargo clippy -p spool --tests` | no new warnings (pre-existing `events.rs` doc_markdown unchanged) |
| `cargo build -p spool` | ok |

No serial test run, no `cargo clean`.

Delta against `/tmp/spool-fullscreen-layout-baseline`: **3 files changed, 0
missing** — `src/ecs/workspace.rs` (implementation), `src/tests/interaction.rs`
(tests), `src/ecs.rs` (doc comment only). No unrelated
`shared_types`/`commands` changes.

## Live acceptance — owned Ghostty

Fixture: owned Ghostty launched with
`XDG_CONFIG_HOME=/tmp/spool-fs-admission/cfg open -na Ghostty.app --args --config-file=…`
(`window-save-state = never`, `window-new-tab-position = current`,
`confirm-close-surface = false`). Owned window identified by diffing the Ghostty
window list before/after launch; the three operator windows (74441, 76818, 76954)
were never targeted.

Binary under test: rebuilt `target/debug/spool`, sha256
`c72014a96a4e61f52f558c9253a222c6c915ee4a2010ff8abeb770e7889fe6eb`, inode
`99755845`. The dev daemon was stopped and restarted onto this build; `lsof`
confirms the running image is inode 99755845, i.e. exactly this hash.

After the live run, one further **comment-only** edit was made to `src/ecs.rs`
(the `NativeFullscreenMarker` doc typo). The final rebuilt binary differs from
the tested one solely by that doc comment: sha256
`1dc54575bd5b033795bf30b54764c3687add41be07aeeb8f94375ef60c170e67`, inode
`99763326`. No executable behavior differs.

| Step | Observation |
|---|---|
| Custom width via real CLI | owned window grown to width 1912, then shrunk to 956 (`spool window width grow/shrink`) |
| Entry | `spool space list`: new Space 791/796/801, `kind=fullscreen`, `visible=true`, `window_count=1`; window's `space_id` = that Space; `commit_suspended=true`; `axprobe` shows the fullscreen surface (1920×1050 at y=30) instead of the windowed one |
| Exit | fullscreen Space retired (`spool space list` no longer lists it), window back on user Space 1 |
| Identity | the window's **native** identity is unchanged across the round trip — `identity.id = 77370`, `identity.pid = 95675` — and exactly one entry for it exists in `window list`. This is native id+pid, **not** the Bevy `Entity` or `WindowIncarnation`; see limitations |
| Protection | `commit_suspended` released to false; `space_reassignment`, `unavailable`, `parked`, `migration` all false; no WindowUnavailable/ReassignmentPending residue |

Raw observations are archived under
[docs/reviews/evidence/fullscreen-exit-admission-2026-09-20/](evidence/fullscreen-exit-admission-2026-09-20/):
`w77370-pre.json`, `w77370-fullscreen.json`, `w77370-post-exit.json`,
`w77370-round2-exit.json` (full `spool window inspect` documents),
`ghostty-before.txt` / `ghostty-after.txt` (owned-window identification), and
`ghostty-config-owned.txt`.

### Limitations on the live evidence (corrections)

An earlier draft of this report overclaimed two things. Corrected:

1. **"Same incarnation" was not demonstrated.** No CLI or serialized surface
   exposes the Bevy `Entity` or `WindowIncarnation` — the `inspect` payload
   carries only native `id`/`pid`/`app_name`/`bundle_id`/`title`. The live run
   therefore establishes *native id and pid continuity* and single-membership,
   not incarnation continuity. Incarnation continuity is a code-structure
   property of this change (the entity is re-armed, never despawned or respawned)
   and is not independently proven by the collected evidence.

2. **No control-window comparison artifact was archived.** During the run a
   control Ghostty was admitted into the same strip and both it and the returning
   window were observed to carry width 1912. That comparison existed only in the
   worker transcript; no file captured it, and the independently archived
   snapshots do not contain the control window. The placement row in the earlier
   draft's table asserting "the returning window's width matched the configured
   preset it was assigned (956)" also does not follow from the archived data:
   `w77370-round2-exit.json` shows width 956, but nothing archived establishes
   which preset that column was *assigned*.

3. **Width cannot discriminate here.** This environment's live config sets
   `preset_column_widths = { 0.33, 0.5, 0.66, 0.75, 1.0 }`, so both the pre-entry
   custom width and the post-exit width are drawn from that cycling preset set
   (956 ≈ 0.5·1912, 1912 ≈ 1.0). `w77370-post-exit.json` shows width 1912 and
   `w77370-round2-exit.json` shows 956; neither separates "retained custom
   intent" from "ordinary admission". **No live observation in this run
   demonstrates that the previous custom width was discarded.**

What the live run *does* support, on the rebuilt binary: native fullscreen entry
and exit really happened (Space created then retired; the AX surface changed and
`commit_suspended` set then cleared), the same native window returned to the user
Space exactly once, and no guard residue remained.

Verdict: live fullscreen round trip — **pass** for entry/exit/return-once; the
"custom width discarded" and "incarnation unchanged" acceptance clauses are
**unverified by the collected evidence** and are supported only by the
implementation's structure (see the code section) plus the unit test's
saved-index assertion.

Fixture cleanup: both owned windows (77370, 77470) closed via their own
`Cmd+W`. Final Ghostty window list is exactly the three operator windows
74441/76818/76954 — untouched. No blanket process kill.

## Dispatch settlement

The first `worker_done` attempts did not settle the dispatch. Cause: `--outcome`
is only accepted together with `--type worker_done`, and the sends omitted
`--type`, so they were recorded as ordinary status messages and the dispatch
stayed `dispatched`. Evidence: replaying the same send shape now returns
`invalid_argument: "--outcome is only valid with --type worker_done."`, and the
run message log (sequences 1–32, contiguous, no gaps) contains no entry for the
RED/GREEN/LIVE milestone subjects — the only settled entries from this worker are
the messages that were actually accepted.

Re-sent with `--type worker_done` and the dispatch/task ids from the original
preamble; accepted with `lifecycle: completed`, and
`dispatch-show --task task_9457966ecf47` now reports `status: completed`,
`completed_at: 2026-09-20T03:57:13.431Z`, `failure_count: 0`.

## Files

- `src/ecs/workspace.rs` — implementation
- `src/ecs.rs` — `NativeFullscreenMarker` doc correction (comment only)
- `src/tests/interaction.rs` — red regression + updated superseded assertion
- `docs/reviews/evidence/fullscreen-exit-admission-2026-09-20/` — archived raw observations

No commit, no merge, per dispatch.
