# Runtime and evidence commits

Read this before committing product code or changing real-machine evidence.

## Two commit kinds

A **runtime commit** changes production code, tests, scripts, runtime config, specs, or agent workflow. It must be built from a clean worktree and becomes the `git.commit` recorded by real-machine manifests.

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

Never use `--no-verify`. Never hand-edit a run ID that was not produced by a manifest.

## Before committing

```shell
git status --short
git diff --check
./.githooks/pre-commit
```

The pre-commit hook runs `scripts/check`; full deterministic and real-machine gates remain in `AGENTS.md`.
