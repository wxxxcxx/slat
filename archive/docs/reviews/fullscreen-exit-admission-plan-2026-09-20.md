# Native fullscreen exit: ordinary admission

Owner: coordinator (design and acceptance); OMP (implementation and tests).

## Contract

The user chose simplicity: exiting native fullscreen uses ordinary new-window
layout admission. It intentionally forgets the previous custom column width,
maximize restore state and stack placement. Current window rules/defaults and
ordinary insertion policy determine the resulting layout.

The tracked Window entity and native lifetime remain unchanged. Reuse the existing
defaults/placement pipeline; do not rediscover or respawn the native window, emit
another birth event, or add a parallel fullscreen placement policy. Cross-surface
identity still uses only paired Space handover (ADR 0013).

## Smallest implementation

On a confirmed return from a retiring native fullscreen Space to a unique surviving
non-fullscreen Space, remove the member from the retiring strip and release its
reassignment barrier. Re-arm ordinary WindowDefaultsPending processing, clearing
stale completion/deferred markers as needed. apply_window_defaults and
apply_window_positions own rules, frame readback and insertion. Do not insert at
the saved pre-fullscreen index first; that would bypass ordinary placement.

Preserve unknown/ambiguous membership waits, fullscreen readback protection and
native write/focus guards. Transient AX errors leave ordinary admission pending.
Remove fullscreen-specific saved placement data if no remaining caller needs it.
Do not generalize this change to normal Space destruction/migration or hidden
window restoration. Avoid snapshots, compatibility branches and new timers.

## Acceptance

- Actual entry/exit reconciliation plus ordinary admission produces the same
  configured insertion/default width as a newly admitted window; previous custom
  width/stack placement is deliberately not restored.
- Same entity/native incarnation; no duplicate membership or synthetic birth.
  Repeated reconciliation is idempotent and unrelated columns retain their intent.
- Unknown/ambiguous destination and fullscreen/transient AX observations do not
  admit prematurely; a later valid observation completes admission.
- Existing startup-fullscreen, background Space, destruction and tab handover
  regressions still pass. Use a focused red regression before implementation,
  then cargo fmt, workspace tests and cargo clippy; no serial tests/cargo clean.
- One bounded owned-Ghostty live fullscreen round trip on the rebuilt binary:
  prove actual entry and exit, compare identity/default placement and final frame,
  retain raw observations and tested/running hashes. A failed fixture action is
  unverified, not a pass. Clean only owned fixtures. No additional broad matrix.

Report changes and evidence in docs/reviews/fullscreen-exit-admission-result-2026-09-20.md.
The coordinator reviews the delta against /tmp/spool-fullscreen-layout-baseline,
checks tests and live evidence, and records pass/fail/unverified. No commit/merge.
