# Native tab: handover-only implementation and test handoff

Date: 2026-09-20. Implementation complete; live acceptance performed and passed
(see [the acceptance record](native-tab-handover-only-acceptance-2026-09-20.md)).

## Decision and change

[ADR 0012](../adr/0013-space-handover-only-native-identity.md) is authoritative:
only paired Space leave/join evidence permits continuity across native surfaces.
Removed AX-anchor lineage, geometry/publication matching, bootstrap replacement
and the old cross-strip insertion path. Private AX presentation checks only veto
unsafe writes/raises; they cannot select continuity.

`src/ecs/handover.rs` binds an edge to its original entity/incarnation and Space,
validates the application and successor inventory, and swaps only the native
target. Column/stack membership, order, width and padding remain intact. The
owning strip is invalidated to restore neighboring frames after temporary
unavailability. Pending edges expire after two seconds without retry renewal;
a bound pending edge also holds AX/lifecycle destruction of its original target.
Space changes and Mission Control entry cancel pending edges.

Same-app candidates wait 100 ms before ordinary admission, allowing a real
handover to consume them without an extra WindowSpawned/layout entry. This wait
is not identity evidence. Pairing uses the measured 50 ms Space-event interval
and existing 200 ms settling guard. Late, lost or ambiguous events can still
prevent continuity; no rejected fallback has been restored.

## Local validation

- `cargo fmt --check` and `git diff --check`.
- `cargo test --workspace`: 1328 passed, 2 ignored (spool: 1196 passed).
- `cargo clippy` and `cargo build -p spool`.
- Independent-window regressions: 22 passed, including no-event negatives,
  original column/padding and other-Space preservation, no extra raises or birth
  event, delayed successor, fixed expiry, reused ID rejection and AX destruction
  during an established handover.

These checks do not establish real Ghostty/Finder acceptance. Earlier failures
remain evidence in [live verification](native-tab-live-verification-2026-09-20.md).

Built debug binary SHA-256:
`4f0642b880d12a53807feea5fcc17b7c083a431f3af02e2eeeda9ac3e9a070ca`.

## Designated live tester

User selected tab `0a5c7562-f3d4-40c0-8c2a-576bcc46cec3`, leaf
`1b688855-acb4-4e0c-97a4-20ecd0e25650`, resolved to current terminal
`term_08e71b47-0c78-4543-9c68-820548180da2` in this cowfish worktree.
The running daemon was PID 9982 from the earlier build: verify actual process
and executable before restarting with this build. Do not mistake a rebuilt
file for a restarted daemon.

Test dedicated Ghostty and Finder fixtures without closing user windows. Record
before/during/after native observations and Spool state for selected-tab close,
switching, repeated 1→2→1 collapse/recreation, and genuine independent-window
creation. Inspect the entire desktop and neighbors, not just window counts:
entity, column/stack, order, width, padding, actual frames, residual offscreen
entries, focus/raises and exact Space membership. Exercise multiple Spaces and
late discovery. Preserve failures and uncertainty; do not call a stable final
snapshot proof of a transiently stable layout. Record results under docs/reviews
and report back to the user. Do not add alternate identity heuristics.
