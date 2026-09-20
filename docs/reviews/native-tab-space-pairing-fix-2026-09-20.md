# Native-tab Space pairing: intake-side qualification

Date: 2026-09-20. Dispatch `ctx_aab04a5b0446`, task `task_f5e9286f3ac1`.

The confirmed Ghostty bug: the notification callback paired raw join/leave
halves greedily, before anything knew which windows Spool tracked.

## The captured failure

Evidence:
[ghostty-raw-1/daemon-slice.log](evidence/native-tab-presentation-acceptance-2026-09-20/coordinator/ghostty-raw-1/daemon-slice.log)
(tracked tab `80892`, successor `80868`, auxiliary `80886`).

```
08:58:46.674774 SpaceWindowCreated space=1 window_id=80868   ← real successor joins
08:58:46.674820 SpaceWindowDestroyed space=1 window_id=80886 ← untracked popup leaves
08:58:46.674868 SpaceWindowDestroyed space=1 window_id=80892 ← the tracked tab leaves
08:58:46.676652 WARN handover source is not tracked; refusing … left=80886 joined=80868
```

The join paired with `80886`, the input-method popup that had just been
destroyed: an *untracked* window. That emitted `SpaceHandover{left=80886,
joined=80868}`, which intake correctly refused — but the join was already spent.
`80892`, the only tracked departure, then had no partner. The successor was
admitted as a **new** window (`entity 221v0`, `frame_commit … entity=221v0`) with
real layout motion, while the original entity kept rendering a border at a
surface that no longer existed.

Root cause: the callback pairer had no access to the tracked window set, so it
could not tell a successor's join from an auxiliary surface's leave.

## Design

Pairing moved from the callback into ECS intake, where the tracked set is known.
The callback now only reports what it saw, with the instant it saw it.

| Site | Change |
|---|---|
| `src/platform/notify.rs` | `HandoverPairing`, `HandoverHalf`, its `Mutex` and its tests deleted. Callback emits `Event::SpaceHandoverHalf { space_id, window_id, joined, at }` per half and `Event::SpaceTransitionObserved { at }` where `settle()` ran. No new FFI, registry or state. |
| `src/events.rs` | Two private variants added; `SpaceHandover` kept as the edge event tests and the host seam name directly. |
| `src/ecs/handover.rs` | `HandoverIntake` owns the halves and the settling guard; `candidates_from_halves` names every pair; `classify_admissions` decides; `resolve`/`release_staged` act on that one decision. |
| `src/commands/query.rs`, `src/lua/convert.rs` | Exhaustive arms: the two private variants are `None` / `NotMarshallable`. |

### Rules intake enforces

1. **A tracked departure is required.** A half's `source: Option<Endpoint>` is
   bound when the leave is **first ingested** and never re-resolved. An
   untracked leave can therefore never be a source, and a recycled `WinID`
   cannot be substituted for the window the evidence actually named.
2. **One Space.** A pair requires `joined.space == left.space`; nothing crosses
   Spaces.
3. **Uniqueness on both endpoints.** One departure with several admissible
   successors, and several tracked departures aiming at one successor, both
   `Refuse` the whole component. Choosing would invent the identity this path
   exists to avoid, and refusing the component as a whole stops a deferred
   member from resurrecting it after its competitor leaves.
4. **Admissible ≠ ready.** A successor competes as soon as Spool tracks it or
   intake stages it **for the same application**; only then must it pass
   `validate` to commit. Otherwise whichever candidate became ready first would
   decide the graph. `classify_admissions` therefore runs before any target is
   taken.
5. **Ambiguity refuses; absence defers.** An edge with no admissible successor
   is `Defer`, keeping the existing 2 s `PendingHandover` bound. This is what
   lets a successor whose AX root or staging lags still continue its departure.

### Clocks

Two clocks, deliberately, because they answer different questions:

- **Pairing** is judged on the halves' own callback `Instant`s
  (`HANDOVER_PAIRING_WINDOW = 50 ms`). Two halves that arrived together are one
  handover even if a frame reads them long afterwards; a pair split across
  frames still pairs when their original timestamps fall inside the window.
- **Retention** is judged on the ECS clock (`Time::elapsed`), the same one
  `pending.observed` uses, so a delayed half stays available for a partner
  arriving next frame and a test that advances the world clock expires it
  deterministically.

Pairing runs **before** the retention prune, so a partner in the next frame is
matched even when the frame delta exceeded the window.

Unchanged, and deliberately so: `HANDOVER_PAIRING_WINDOW` (50 ms),
`SPACE_SWITCH_SETTLING` (200 ms), `HANDOVER_TTL` (2 s), `ADMISSION_GRACE` /
`PRESENTATION_HOLD` (100 ms). **No new constant, no new timer, no widened or
refreshed deadline.** The settling guard stays one global `Option<Instant>`,
cleared only by a newer transition, never by wall age: a transition read late
still refuses the halves it caused. Transitions are recorded **before** the
`SpaceChanged` / `SpaceDestroyed` / Mission Control early-return branch, which
would otherwise erase the suppression a real Space change just armed.

A decided pair releases exactly its own two halves, by intake token carried on
the edge, so a duplicate or a re-read cannot regenerate a fresh deadline.

## Verification

Targeted runs, raw exit codes, no grep-masked status:

| Command | Result |
|---|---|
| `cargo test -p spool -- space_pairing::` | 10 passed, 0 failed (exit 0) |
| `cargo test -p spool -- platform::notify::` | 12 passed, 0 failed (exit 0) |
| `cargo test -p spool -- independent_windows:: presentation_hold::` | 41 passed, 0 failed (exit 0) |
| `cargo test -p spool` | 1249 passed, 0 failed, 2 ignored (exit 0) |
| `cargo fmt` | clean (exit 0) |
| `cargo clippy -p spool --all-targets` | no warnings in `events.rs`, `notify.rs`, `handover.rs`, `query.rs`, `convert.rs` (exit 0) |

Two `unchecked_time_subtraction` warnings remain in `src/tests/space_handover_intake.rs`,
which worker D owns.

### Tests

`src/tests/space_pairing.rs` (10) replays the captured triple and its
negatives:

- the **actual raw triple** — join, untracked popup leave, tracked leave — with
  the original entity surviving, no new admission, and one strip entry;
- the same pair in the **opposite delivery order**;
- a pair whose successor is **published a frame later** (evidence preserved,
  then committed);
- halves read a frame late, still one handover by their **original timestamps**;
- a **repeated half** producing no second edge;
- **two tracked departures** with one successor, and **one departure with two
  joins** — neither rebinds; the joining surfaces are admitted ordinarily;
- a **Space-change burst** whose halves never pair;
- an untracked join/leave pair changing nothing;
- an **auxiliary join** beside the real successor, with the successor staged a
  later frame, still committing to the original entity.

`src/tests/space_handover_intake.rs` (worker D) covers the remaining raw-intake
regressions. Existing `independent_windows.rs` and `presentation_hold.rs` Space
handover tests were **not** modified and still pass against the direct
`SpaceHandover` seam, which now goes through the same classification and
transaction.

## Follow-up: qualification must not be first-wins

Core review found three places where intake still let arrival order decide
instead of evidence, all fixed in `src/ecs/handover.rs`:

1. **Staged release honoured edge order.** `release_staged` matched a staged
   successor with `position(edge.joined == id)`, so a `Defer` edge from a
   different-application source earlier in the batch could shadow the `Commit`
   edge for that same successor later in it — the surface stayed staged while
   its actual replacement was never applied. Resolution now selects by
   admission precedence (`Commit` > `Defer` > `Refuse`), which is the
   authoritative classification for that successor.
2. **A known-ineligible successor was deferred.** A successor belonging to
   another application is not weak evidence, it is evidence about something
   else, and holding it kept an unrelated window out of ordinary admission for
   the full 2 s edge TTL. A successor is now one of three standings — `Unknown`
   (deferred; readiness may be a frame behind), `Eligible` (competes, then must
   pass `validate`), `Ineligible` (refused) — where `Ineligible` covers a
   foreign application, the departure itself, and a blocked window. A blocked
   target keeps its existing refusal protection rather than being deferred: its
   protection is that Spool will not act through it, and deferring would only
   delay that while holding the surface.
3. **Evidence was consumed before it was decided.** Halves were released for
   every non-`Defer` admission *before* `release_staged` ran, so a `Commit`
   whose successor was not yet ready (`validate` → `Wait`) had its halves
   erased: a second admissible successor joining inside the original pairing
   window could not compete, and the first candidate would later commit alone.
   Evidence is now consumed after staged resolution and **filtered against the
   tokens any surviving edge still depends on**, so a pending commit keeps its
   halves and ambiguity can still be discovered. Original 50 ms retention is
   unchanged and no deadline is renewed.

Stale-source purge also moved after `release_staged`, so a **staged** rebind
invalidates leftover edges on the old endpoint exactly as an already-admitted
one does; previously those edges survived until the next frame and kept the
succeeded pair's left half marked as still in use.

### Verification of the follow-up

| Command | Result |
|---|---|
| `cargo test -p spool -- space_pairing:: space_handover_intake::` | 35 passed, 0 failed (exit 0) |
| `cargo test -p spool` | 1271 passed, 0 failed, 2 ignored (exit 0) |
| `cargo fmt --check` | clean (exit 0) |
| `cargo clippy -p spool --all-targets` | no warnings in `handover.rs` (exit 0) |

Each fix was checked against its own counterfactual, so the tests discriminate
the bug rather than restating the code:

- restoring the old `position()` lookup in `release_staged` turns worker D's
  `a_foreign_edge_does_not_shadow_the_committing_edge` red;
- removing the survivors filter from evidence consumption turns this worker's
  `a_wait_commit_keeps_its_evidence_for_a_later_competitor` red — it fails with
  the first candidate committed (`left: None, right: Some(61v0)`) and passes
  once pending evidence is preserved.

Ownership after the split: raw-intake regressions live in
`src/tests/space_handover_intake.rs` (worker D), including the two named above
and `a_foreign_staged_successor_admits_after_the_intake_grace`. This worker owns
`src/tests/space_pairing.rs` (11 tests) and the runtime.

That consumption test originally used the default 100 ms ECS frame, which
crossed the whole 50 ms pairing window in one frame and pruned the first half
before its rival arrived — so it passed for the wrong reason. It now runs 16 ms
frames, which is what makes the counterfactual above decisive.

## Not claimed

Live acceptance is **not** claimed: no GUI, daemon, build or running-binary
action was taken from this worker, and the reproduction was replayed in the ECS
harness rather than against the desktop. Root owns the build and the live
reproduction on the operator's machine.
