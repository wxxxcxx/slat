# Runtime and evidence commits

Read this before committing product code or changing real-machine evidence.

## Two commit kinds

A **runtime commit** changes production code, tests that live outside `#[cfg(test)]` code, scripts, runtime config, specs, or agent workflow. It must be built from a clean worktree and becomes the `git.commit` recorded by real-machine manifests.

A change whose whole diff sits inside `#[cfg(test)]` code is **not** a runtime change: `scripts/check-doc-contracts`'s `path_change_is_test_only()` accepts a Rust file when every changed line is inside a `#[cfg(test)]` region, or when the file is declared by `#[cfg(test)] mod <name>;` — that second branch exempts the whole file, while every other file is judged line by line. Fixing a test expectation therefore does not force a real-machine rerun; a file that also holds production code only qualifies while the diff stays inside its test region.

An **evidence-only descendant** follows a completed runtime run. It may only update:

- ticket `Status`, acceptance boxes, `## Answer`, `## Comments`, and `Evidence`;
- `spool-feature-evidence-v1` JSON;
- `## Current HEAD Evidence` in `docs/agents/real-machine-regression.md`.

`scripts/check-doc-contracts` compares the evidence runtime SHA to the current tree. If runtime files appear after that SHA, do not bypass the check.

## If the check fails

Use `git status` and compare the current evidence SHA with `HEAD`.

1. **The runtime commit is not pushed and the new change belongs to it**
   - Squash/amend the new runtime change into that commit.
   - Re-run the required deterministic tests and real-machine cases.
   - Do not create an evidence-only descendant first.

2. **The runtime commit is already published**
   - Put the new runtime change in a new runtime commit.
   - Run the required real-machine cases against that clean commit.
   - Follow it with an evidence-only closeout commit.

Do not use `--no-verify` by default. Ticket WIP and final commits may skip the hook; the orchestrator runs the guard at the merge point. Never hand-edit a run ID that was not produced by a manifest.

## Full-suite output handling

Run every full test suite with stdout and stderr redirected to a dedicated log such as `/tmp/spool-cargo.log` or `/tmp/spool-test-fast.log`. Do not use `head`, `tail`, or another pipeline as the only evidence that the suite passed or failed. Inspect the log file itself and retain it until the run is reported.

To locate failures, extract only the relevant signals from the log: lines beginning with `---- `, `FAILED`, `error[E`, `panicked at`, and `test result:`. For example:

```shell
rg -n -- '---- |FAILED|error\[E|panicked at|test result:' /tmp/spool-cargo.log
```

After a failure, rerun the affected test names or independent failure clusters in parallel; do not rerun the whole package as the default diagnostic step. Respect any repository-provided test lock when a cluster is desktop-disruptive.

Before committing, report which suites ran and which produced truncated or unread output in the ticket or handoff. Never treat a log whose relevant output was not fully read as a pass.

## Before committing

Before committing, run `cargo fmt --all` and confirm the diff is clean:

```shell
cargo fmt --all
git status --short
git diff --check
```

Ticket WIP and final commits may pass `--no-verify`; the orchestrator runs `./scripts/check` at the merge point. The hook is workspace-wide — clippy across all targets plus workspace, ledger, IPC, and doc contracts — so running it inside every ticket is slow and expensive. Full deterministic and real-machine gates remain in `AGENTS.md`.
