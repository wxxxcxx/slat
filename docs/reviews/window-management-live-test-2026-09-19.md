# Window management live test

Date: 2026-09-19. Scope: run the `cowfish` worktree's debug binary against the live
desktop and exercise the resource CLI's window, layout, Space and display actions.
Two defects found: one fixed and verified here, one reproduced and left open for
its own investigation.

## Environment and method

No launchd agent was installed for this run. The plist at
`~/Library/LaunchAgents/com.wxxxcxx.spool.plist` still points at
`/Users/W/Workspace/Personal/spool/target/debug/spool`, a binary that no longer
existed, so the daemon was started directly (per the operator's instruction):

```sh
cd <worktree> && ./target/debug/spool service run
```

Resulting baseline: one display (1920x1050, id 2), one user Space (id 1) plus one
fullscreen Space (id 576), six tiled columns and one floating Chrome window on
Space 1. `ax_trusted`, `screen_recording` and `separate_spaces` all reported
`true`. Padding was `top/bottom/left/right = 4`.

Evidence classes below are marked **[measured]** (observed on the live desktop or
from daemon output) and **[code]** (read from source).

## Defect 1 — a numbered focus selection never reached the daemon (fixed)

### Symptom

```sh
$ spool window focus --nth 3
acceptance_unknown: the peer has exited        # rc=1, focus unchanged
```

Reproducible every time, for every ordinal in and out of range. The daemon stayed
alive throughout — the message describes the *connection*, not the daemon.
**[measured]**

The daemon log named the real failure twice per attempt:

```
WARN spool::reader: reading IPC request error=the frame could not be decoded
```
**[measured]**

### Root cause

`Direction`'s two serde directions disagreed. `Serialize` was derived, so
`Nth(2)` rendered as `{"nth":2}`; the hand-written `Deserialize` accepted only a
name (`"east"`) or a 1-based position (`3`). A standalone probe over the JSON
form made it unambiguous:

```
East   -> {"window":{"focus":"east"}}        -> Ok(Window(Focus(East)))
Nth(1) -> {"window":{"focus":{"nth":1}}}     -> Err("data did not match any variant of untagged enum Repr")
```
**[measured]**

That JSON is not incidental: `Action` travels to the daemon as a JSON *string*
nested inside the postcard frame (`wire::named_action`), so the daemon decodes
what this `Serialize` impl wrote. The reader classified the decode failure as a
connection error, which is why the client reported a dead peer rather than a bad
selection. **[code]**

The bug is present identically on `main` — `crates/shared_types/src/commands.rs`
was byte-identical across both worktrees. **[measured]**

### Why no test caught it

`wire::tests::every_request_survives_the_wire` round-tripped only
`Direction::East`, and only through `Request::Dispatch`. Nothing carried a
numbered direction, and nothing carried it through `Request::Command` — the path
the CLI actually uses. `every_operation_round_trips_through_argv` covers the argv
encoding, which was never broken. **[code]**

### Fix

A hand-written `Serialize for Direction`, the exact inverse of the existing
`Deserialize`: a name for the named variants, a 1-based position for `Nth`. The
binary spelling (`DirectionRepr`) is untouched, so postcard bytes are unchanged —
only the JSON-inside-postcard form became symmetrical. The numbered branch
refuses rather than emitting a position the reader would reject, keeping the pair
invertible for every input instead of almost every input.

Files: `crates/shared_types/src/commands.rs` (impl + unit tests),
`crates/shared_types/src/wire.rs` (numbered focus added to the wire round trip).

### Verification

```sh
$ spool window focus --nth 3     # rc=0, focused column 3
$ spool window focus --nth 1     # rc=0, focused column 1
$ spool window focus --nth 6     # rc=0, focused the last column
$ spool window focus --nth 99    # rc=1, rejected: column out of range
```
**[measured]**

`cargo test -p spool-shared-types` 93 passed; `cargo test -p spool` 1174 passed;
`cargo test --workspace` green; `cargo clippy` and `cargo fmt` clean. **[measured]**

## Defect 2 — a graceful exit shrinks every tiled window (open)

### Symptom

Each graceful stop/restart narrows every tiled window by exactly `2 * horizontal
padding` (8 px here). Monotonic, unbounded, and unaffected by idling.

Measured with the daemon stopped, so only the daemon's own exit path could have
written it — native widths before and after a single graceful stop **[measured]**:

| window | with daemon running | after graceful stop |
| --- | --- | --- |
| 70657 | 1382 | 1374 |
| 65453 | 832 | 824 |
| 143 | 534 | 526 |

The same test on `main` reproduced it (1374 -> 1366, 824 -> 816, 526 -> 518), so
this is not specific to the `cowfish` branch. **[measured]**

Repeated restarts walk the retained column widths down by the same 8 px each
time **[measured]**:

```
730,1414,864,566,1318,1086
730,1406,856,558,1310,1078
730,1398,848,550,1302,1070
```

Idling does not drift — the same values held for 30 s at t+0, +5, +15, +30.
**[measured]**

Throughout, the retained slot width and the window's true native width stay
exactly `2 * padding` apart (slot 566 / native 558, 1318 / 1310), which is the
documented logical-vs-native relationship and is not itself the defect. **[measured]**

One restart in the series produced zero drift. The defect is therefore not
perfectly deterministic; it needs a repeat count that distinguishes a race from a
constant, and that is part of the open work below. **[measured]**

### Mechanism (strongly indicated, not yet confirmed end to end)

Two geometry spaces meet in the window backend **[code]**:

- `Window::frame()` / `update_frame()` answer in **padded** space — the native
  rectangle grown by `WindowPadding` on every edge.
- `set_frame(target)` takes **padded** space and writes native geometry as
  origin + padding, size - 2 * padding (`set_ax_position`, `set_ax_size`).

The launch snapshot is captured at spawn, *before* padding is applied
(`apply_window_defaults` sets it later), so `LaunchWindowSnapshot.frame` holds a
**native** rectangle. On exit, `restore_launch_windows` feeds that rectangle back
through `set_frame`, which interprets it as padded. The write therefore grows the
origin by padding and shrinks the size by `2 * padding`.

The reason the existing guard cannot see it: the readback is also in padded space,
where the write looks like a perfect no-op — the origin shift and the size shrink
cancel exactly. `restore_frame`'s `target == current` comparison is satisfied
while the OS rectangle narrows. That would also explain why only startup windows
drift: runtime windows have no snapshot and take the `current`-based path.

This is consistent with the observed shrink being exactly `2 * horizontal
padding`, but it has not been traced through the startup re-derivation that also
drops the retained intent, and the mechanism is therefore recorded as indicated
rather than proven.

### Not yet established

- Why the retained column intent *also* drops by 8 per restart rather than
  surviving the exit write — needs the `refresh_column_width_defaults` /
  `apply_window_defaults` ordering traced for a fresh process.
- Whether the one zero-drift restart was a race, and what it raced against.
- Whether the shrink has a floor (a minimum-size constraint) or runs until
  something else refuses.

## Other observations (not defects)

- `window focus other-layer` and `window focus floating` report
  `rejected: focus target not found` when the Space has no window in the other
  tier. The behaviour is defensible; the message conflates "there is no other
  tier" with "the named target does not exist". **[measured]**
- On the fullscreen Space 576, a floating window was the active window while
  `move west`, `window width grow`, `shrink height` and `center` all reported
  `rejected: window unavailable`. The same actions succeeded on Space 1 after
  toggling that window to floating, so the refusals track the fullscreen Space
  rather than the window. Worth a clearer code if this is intended. **[measured]**
- `spool service logs`, `service install/reinstall`, `launcher install` and the
  Lua `spool.action` surface were not exercised.

## Actions exercised successfully

Directional focus (west/east/north/south), ordinal focus (first/last/next/
previous, by native id, and `--nth N` after the fix), window reorder
(west/east), width presets (grow/shrink), height grow/shrink inside a stack,
maximize/restore, center, snap, toggle floating (both directions), toggle stack
(both directions), equalize, balance, Space focus, `focus <id> --space <id>`
across Spaces, reconcile, `bar toggle-collapse`, `mouse next-display`, and
`session watch`. All returned accepted receipts and converged in the retained
state. **[measured]**

## Reproduction caveats

The desktop locked partway through the run (`CGSSessionScreenIsLocked=Yes`), at
which point the CG window list emptied and the daemon reported
`Initialization: found (0, Some(0)) windows`. Live window testing is impossible
while locked; the run resumed after unlock.

## Triage backlog, in suggested order

1. **Exit shrink (defect 2)** — the only finding that writes wrong geometry to
   the live desktop. Filed as [issue 05](../wayfinding/runtime-state/issues/05-exit-restore-padding-space.md)
   with mechanism, evidence and the open questions. Start here.
2. **Why the retained column width drops with it** — probably the same seam as
   (1); confirm before treating it separately.
3. **The single zero-drift restart** — repeat count to decide whether it is a
   race; affects whether (1) is a deterministic arithmetic slip or a timing
   window.
4. **`focus floating` / `focus other-layer` message** — `focus target not found`
   conflates "no window in that tier" with "unknown id". Diagnostics only.
5. **Fullscreen-Space refusals** — `window unavailable` for move/grow/shrink/
   center on an active floating window in Space 576. Confirm intended, then give
   it an accurate code.

Items 4 and 5 are not defects on the current evidence; they are recorded so the
message vocabulary can be settled deliberately rather than by accident.
