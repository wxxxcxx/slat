# Space handover is the only native window continuity evidence

Status: Accepted by the operator, 2026-09-20.

A native tab change may replace its AX root and WindowServer surface. Spool
recognizes continuity between different surfaces **only from a paired Space
leave/join event**. Retained AX chrome identity, matching rectangles and
publication withdrawal are not alternative identity predicates. Missing or
ambiguous handover evidence never authorizes a merge; improve this one evidence
path instead of accumulating fallback schemes. This principle governs subsequent
implementation, research and review.

The application owns native tab count, order, selection and internal layout.
Spool preserves the independent outer frame's entity, owning Space, column/stack
identity, original layout intent and padding when rebinding its native target.
A handover carries its Space all the way to the transaction. Validate the
application, bound original incarnation, successor inventory and current Space;
reject known transitions and contradictory ownership. Temporal pairing is
fallible evidence, not a system-provided permanent tab-group identity.

AX chrome may remain private to the backend **only as a write/raise safety
check**: it can refuse to operate through a stale target. It must not choose
another entity's identity or rebind a handle, including from the focus path.

The intake briefly holds same-application AX candidates so that an arriving
handover can replace the original target before layout or WindowSpawned
publication. This delay is not another identity predicate: only a handover can
consume a candidate as a replacement. Final disposal of an AX/audit-confirmed
departure uses the same 100 ms intake grace: Finder can tear down the outgoing
surface before its paired Space events arrive (measured 28 ms). Disposal is
bound to the original entity and incarnation, never renewed by repeated
observations, and proceeds normally without an edge. This changes disposal
timing, not the continuity predicate. The pending edge has a fixed deadline,
never renewed by retries; absent evidence eventually takes the ordinary
admission path. Late events and event loss remain explicit acceptance risks,
not reasons to restore the rejected predicates.

Supersedes the multi-predicate proposal in
[tab-transparency-design-2026-09-19.md](../research/tab-transparency-design-2026-09-19.md)
and [ADR 0012](0012-identity-source-fallback-keeps-the-entity.md), whose
retained-anchor identity predicate and geometric/publication fallbacks this
decision withdraws. The research records that describe the earlier assessment
remain as measurements, not as the current contract.
