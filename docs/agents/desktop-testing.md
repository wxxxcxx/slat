# Desktop-disruptive test serialization and evidence

`feature-preflight`, `test-system`, and `real-machine-regression` re-exec through `scripts/desktop-test-lock`. They share one repository-wide lock, so a second destructive run waits instead of stealing Space, focus, pointer, or input state. Keep direct system probes behind those wrappers.

Resolved tickets use `Evidence:` to point at a `spool-feature-evidence-v1` JSON document. That document is the single source of truth for profile status, command outcomes, runtime commit, run IDs, and referenced case facts, and `scripts/check-doc-contracts` reads the committed JSON and runbook section rather than machine-local run artifacts, so it never needs `.build/real-machine-regression/`. The human-readable ticket Answer is explanatory only.

A runtime code commit is the manifest's clean `git.commit`. Later evidence-only descendants may update ticket `Status`, `Evidence`, acceptance boxes, `## Answer`, `## Comments`, the structured evidence JSON, and the runbook `## Current HEAD Evidence`. Product code and other runtime/test behavior require a new runtime commit and fresh real-machine evidence.


## Space preparation evidence

Fixture cases create their helper windows on a canonical user Space: the probe switches the active display to its first `UserDesktop` in managed order before launch and restores the original afterwards. The probe emits `space_preparation` (`status`, `original`, `prepared`, `switched`) and `run_probe_case` copies it onto the case record as `spacePreparation` in `cases.jsonl` and `manifest.json`. A case that cannot reach the canonical Space reports `SKIPPED` with a `space-prep:` reason and the runner records `BLOCKED`; never read that as `PASS`.


## Synthetic pointer gestures

Run one synthetic pointer gesture at a time. A gesture includes its own down, drag, up, and any post-up observation. Do not start a second async gesture until the first gesture's handle, overlay, or tree fact is observable; otherwise event order becomes nondeterministic and the probe can report a false failure.

The system probe serializes its built-in mouse sequence helpers with a shared lock. New probe entry points that synthesize pointer input must use the same lock or a blocking sequence helper.

When a primary probe case fails, the runner force-cleans probe-owned daemons and helpers before deciding the cleanup result. If that forced cleanup succeeds, the primary failure remains the only FAIL and the repair is recorded in `cleanupWarnings`; `RM-CLEANUP-001` fails only when residue remains after forced cleanup.

`cleanup-system-probes` reads orphan daemons through `ps eww`, which appends the whole environment to the command line. Because the runner writes that diagnostic into `stdout.log` and `manifest.json`, the printed line redacts the environment by default: only the allowlisted keys (`HOME`, `PATH`, `TMPDIR`, …) keep their values, every other value becomes `<redacted>`, and a credential-shaped key (`*TOKEN*`, `*SECRET*`, `*AUTH*`, `*SESSION*`, `*PAIRING*`, `*PROXY*`, …) is omitted entirely. Never print the raw `ps eww` command into evidence; add a new key to the allowlist only when a reader needs its value.


## Latency measurement baseline

Before measuring an interactive latency, drain the daemon's current geometry work and prove it is responsive:

1. wait at least `750ms` after the previous state-mutating action;
2. issue three lightweight `status` RPCs;
3. require every response within `75ms`;
4. only then synthesize the measured pointer gesture.

Run the performance probe before later RPC operations that change tree geometry. A settled reconcile from an earlier scenario must not be included in the next gesture's latency.
