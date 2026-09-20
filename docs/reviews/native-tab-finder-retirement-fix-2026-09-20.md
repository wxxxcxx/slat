# Finder selected-tab close: retirement before Space handover

## Reproduced failure

Whole-desktop concurrent sampling exposed a defect missed by the earlier
sequential acceptance run: Finder selected-tab close changed the retained
column identity (13 → 14 → 15; minimized repro 15 → 16), even though ordinal,
width and sampled frame remained unchanged.

Minimal sequence: create a second tab, switch back, switch forward, close the
selected tab (`Cmd+T`, `Ctrl+Shift+Tab`, `Ctrl+Tab`, `Cmd+W`).

The daemon trace established the ordering:

- 23:46:34.047329Z: lifecycle audit confirmed surface 75505 missing from AX and
  WindowServer and retired its entity.
- 23:46:34.071742Z / .071780Z: Space join 75499 and leave 75505 arrived.
- 23:46:34.074987Z: the paired handover was rejected because its source was no
  longer tracked. Ordinary admission allocated another column.

The pair existed. The failure was premature disposal approximately 28 ms before
its consumption, not missing pairing or a need for another identity predicate.

## Fix

`SurfaceAdmissions` now stages final AX/audit disposal for the same 100 ms grace
used by candidate intake. Requests bind the original entity, native ID and
incarnation. Repeated observations do not renew the deadline; a real handover
can consume the source, and its own bounded pending deadline can hold disposal
while the successor is unavailable. Rebinding/ID reuse invalidates the old
request. Without a handover, normal destruction completes when the grace ends.

Both destruction entry points use this module. No AX-anchor, geometric or
absence-timing identity matching was added. The disposal delay is not evidence
that two windows are the same. ADR 0013 and the architecture document describe
this timing boundary. Ordinary close may take an additional 100 ms to retire
from layout; lost/later events remain an explicit limitation.

## Definitive AX teardown while WindowServer retains a surface

The ordinary-close check also found Ghostty retaining unavailable entries after
its AX list became empty while WindowServer kept offscreen surfaces. Those
entries eventually disappeared, but the first captures did not establish which
late signal caused disposal. A fresh diagnostic run read the retained AX root
in this disagreement: it returned `kAXErrorInvalidUIElement` (-25202), proving
that root was gone even while its surface still existed. That diagnostic run
itself disposed quickly; it does not prove the root result in earlier long-lag
runs.

The audit now treats **complete AX omission plus the retained root's explicit
invalid-element error** as definitive teardown and uses the same bounded
retirement path. A transient `kAXErrorCannotComplete` (-25204), a generic error,
an incomplete inventory, or a live root is not equivalent. This is a lifecycle
observation, never evidence for merging with a successor. A regression holding
the WindowServer surface indefinitely failed before this change and passes
now; unknown-root and later-handover cases are covered separately.

## Automated validation

Two regressions failed before the fix and passed afterward:

- `finder_close_before_space_handover_keeps_the_original_column`
- `finder_audit_retirement_before_space_handover_keeps_the_original_column`

Both retain the exact original ECS entity after a 32 ms teardown-before-pair
sequence. Additional tests verify no-edge expiry and safe native ID reuse.

`cargo test --workspace`: 1335 passed, 2 ignored (spool: 1203 passed).
`cargo fmt --check`, `cargo clippy`, `cargo build -p spool`, and
`git diff --check` pass. No temporary runtime debug logging was added.

Build SHA-256:
`7a3fdd81560ac40e7065c45ab2b83936b28baf33ada95f1cc9330966734d1108`.

## Live validation

[Final live acceptance](native-tab-final-acceptance-2026-09-20.md) records the
user-designated tester's results, independently replayed by the implementation
agent: Finder's original four-handover sequence and Ghostty's twelve handovers
preserve column identity and sampled frames; whole-desktop neighbour checks pass.
A baseline-asserted ordinary close removes the row and column in about 0.67 s.
The comment-only final rebuild is running (PID 3913, executable inode 99701345
verified against disk); behavioural tests ran on the immediately preceding,
behaviour-identical build 1531bef3.

The earlier Ghostty long-lag cases were not reproduced on the final build and
have not been fully causally explained. This is bounded acceptance, not proof
that every delayed-close case is eliminated. Sequential query read skew and
unobserved intervals between samples remain explicit limits.

See [acceptance evidence audit](native-tab-acceptance-audit-2026-09-20.md) for the
sampling/reporting corrections that made this defect visible.
