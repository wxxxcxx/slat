# Desktop-disruptive test serialization and evidence

`feature-preflight`, `test-system`, and `real-machine-regression` re-exec through `scripts/desktop-test-lock`. They share one repository-wide lock, so a second destructive run waits instead of stealing Space, focus, pointer, or input state. Keep direct system probes behind those wrappers.

Resolved tickets use `Evidence:` to point at a `spool-feature-evidence-v1` JSON document. That document is the single source of truth for profile status, command outcomes, runtime commit, run IDs, and referenced case facts. The human-readable ticket Answer is explanatory only.

A runtime code commit is the manifest's clean `git.commit`. Later evidence-only descendants may update ticket `Status`, `Evidence`, acceptance boxes, `## Answer`, the structured evidence JSON, and the runbook `## Current HEAD Evidence`. Product code and other runtime/test behavior require a new runtime commit and fresh real-machine evidence.
