# Feature slices and review circuit breaker

This document governs implementation slices for features that cross multiple crates or platform layers.

## Vertical slices only

- A ticket delivers one user-visible capability end to end. It may cross domain, IPC, daemon, platform, CLI, config, and tests where that capability requires them.
- Do not create horizontal tickets such as schema-only, domain-only, platform-only, or daemon-only work. A shared prerequisite is valid only when it is explicitly a preparatory ticket and is followed by a user-visible slice.
- One implementation diff should complete and review one capability. Do not implement several independent commands in the same review window.
- A ticket declares `Requires:` with the environment profiles needed to prove it, or `none`.

## Frontier and review units

A downstream ticket is unblocked when every blocker's implementation commit is merged into the integration branch. The blocker may stay `claimed` until the final integration review; waiting for `resolved` here creates a deadlock between dependency order and review order.

In `/w-implement-spec`, each ticket commit range is the capability review unit. The final integration review verifies cross-ticket interactions and regressions; the intentional composition of already-reviewed ticket ranges is not retroactively a multi-capability slicing violation.

## Resolved means review-complete

Set `Status: resolved` only when all of the following are true:

- Every acceptance box is checked, except a real-machine box explicitly marked `待人工验收`, `UNVERIFIED`, or `environment-blocked`; that box stays unchecked and its declared profile stays non-`PASS`.
- `## Answer` records executable commands and outcomes, backed by the structured `Evidence:` source.
- The capability-specific code review has no remaining high- or medium-severity finding.
- Required real-machine profiles are `PASS`, or the ticket explicitly remains blocked and does not claim the capability works.

A deferred box never becomes a `PASS`: record it under the Answer's real-machine boundary with the missing profile, and leave the implementation claim in the Answer scoped to deterministic evidence.

`tests passed` alone does not mean a platform capability is verified.

## Review circuit breaker

After a review finds new high- or medium-severity cross-module issues:

1. Fix only the confirmed findings when the change remains inside the same slice.
2. If the next review finds another new cross-module class of issue, stop patching.
3. Re-slice the work before another implementation pass. Do not use repeated code review as the primary design process.

Re-slicing is mandatory when the diff contains multiple independent user-visible capabilities, spans an unavailable hardware profile, or changes tickets from horizontal layers.

## Capability profiles

Before starting a ticket with `Requires:`, run:

```shell
./scripts/feature-preflight --json
```

For write-path acceptance that needs real WindowServer behavior, also run:

```shell
./scripts/feature-preflight --deep --json
```

A missing profile is `BLOCKED`; do not implement speculative hardware behavior and report tests as evidence.
