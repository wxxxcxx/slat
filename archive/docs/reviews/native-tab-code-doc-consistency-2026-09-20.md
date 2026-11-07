# Native tab implementation/documentation consistency review

Date: 2026-09-20. Two independent review axes: Standards and Spec.

Scope: current cowfish working tree, including uncommitted native-tab changes.
Baseline: `f657562341f5747feb05592984f4109b8f997945` (HEAD at review time).
Because the request concerns current implementation, the comparison is
`git diff f657562341f5747feb05592984f4109b8f997945 -- <scoped paths>`, not an
empty HEAD-to-HEAD three-dot comparison. There are no intervening commits.

Scoped paths: `src/ecs.rs`, `src/ecs/{focus/stacking,reconcile,systems,triggers}.rs`,
`src/events.rs`, `src/manager/windows.rs`, `src/platform/notify.rs`,
`src/tests/{independent_windows,mocks}.rs`, `src/commands/query.rs`,
`src/lua/convert.rs`, `docs/CONTEXT.md`, and the native-tab research/review documents.
Unrelated protocol and exit-restoration changes are excluded.

Sources: AGENTS.md, docs/ARCHITECTURE.md, docs/CONTEXT.md, ADR 0006/0007,
the declarative-state ownership decision, and the September 19 native-tab
research/design records. The local Markdown issue-tracker configuration exists.
ADR 0012 is referenced by research but is absent from this checkout; its contents
are not assumed. Research proposals and historical observations are not treated
as completed implementation contracts.

## Standards

### Explicit documented constraints

1. **[P1] Handover inserts the same entity into other Spaces.**
   [triggers.rs:1812](../../src/ecs/triggers.rs#L1812) captures a column ordinal
   without its owning strip; [the loop at 1830](../../src/ecs/triggers.rs#L1830)
   inserts into every `LayoutStrip` that lacks the departed entity. With multiple
   retained Spaces, unrelated strips acquire the window even if the original
   strip remains correct. This violates the
   [ownership decision](../wayfinding/declarative-state/issues/05-state-ownership.md#L35):
   “窗口目标归属为单一权威”, “跨 Space 编辑先全量验证再提交”, and the acceptance
   condition forbidding dual layout ownership. Restrict the operation to the
   validated owning layout transaction.

2. **[P2] The new handover path does not preserve the original padding.**
   [triggers.rs:1803](../../src/ecs/triggers.rs#L1803) transfers the successor's
   whole `Window` to the survivor without copying the original horizontal and
   vertical padding. The existing adoption path explicitly copies both at
   [1614](../../src/ecs/triggers.rs#L1614). If the objects have different padding,
   the new path changes the original window's layout parameters, contrary to
   [ARCHITECTURE.md:38](../ARCHITECTURE.md#L38): “preserving its layout slot and
   padding”. Preserve these parameters through a shared replacement operation.

### Judgment call

3. **Possible Duplicated Code / Divergent Change.**
   `adopt_window_representation` and `rebind_across_space_handover` implement the
   same domain operation separately. The latter omits the former's padding,
   observed-frame update and synchronization-state cleanup. The duplicate
   operation now has different postconditions. A shared internal replacement
   lifecycle is preferable to independently patching each path. This is a code
   smell judgment, not a tooling-enforced or blanket ECS violation.

Standards: 3 findings (2 explicit constraints, 1 judgment call); most severe:
cross-Space duplicate layout ownership.

## Spec

1. **[P1] Handover inserts the same entity into other Spaces.**
   [CONTEXT.md:40](../CONTEXT.md#L40) defines the handover “on that Space” and
   promises preservation of the original column. The
   [implementation](../../src/ecs/triggers.rs#L1812) retains only an ordinal,
   then inserts into all strips lacking the entity. The
   [event](../../src/events.rs#L186) also drops Space identity, unlike the
   `SpaceHandover { left, joined, space_id }` documented in
   [the implementation record](../research/space-handover-signal-2026-09-19.md#L178).

2. **[P2] Claimed event transparency is not implemented.**
   [The implementation record](../research/space-handover-signal-2026-09-19.md#L186)
   says “脚本与原始事件流只看到『一个窗口』”. But ordinary successor admission emits
   [WindowSpawned](../../src/ecs/triggers.rs#L2002) before a later handover;
   [Lua](../../src/lua/convert.rs#L128) and
   [raw query events](../../src/commands/query.rs#L617) still expose spawn/destroy.
   Suppressing `SpaceHandover` and later removing an entity cannot retract an
   event already delivered to a user script. This contradicts an “implemented”
   claim, not merely the unimplemented transparency proposal.

3. **[P2] Deferred handovers can renew indefinitely.**
   [The implementation record](../research/space-handover-signal-2026-09-19.md#L184)
   states “TTL 2s”. If joined is tracked but left is absent, the
   [per-frame resolver](../../src/ecs/triggers.rs#L1878) takes and retries the
   edge; [rebind](../../src/ecs/triggers.rs#L1779) defers it again with
   [a fresh timestamp](../../src/ecs/reconcile.rs#L211). Provided retries remain
   less than two seconds apart, the edge never expires. A later reuse of the
   departed integer ID can therefore be associated with stale evidence. Preserve
   the original observation time across retries.

4. **[P2, factual drift] Departure protection is unreachable for the production event.**
   [The event documentation](../../src/events.rs#L195) says the extra departure
   event prevents an ordinary destruction before successor tracking. The
   [production producer](../../src/platform/notify.rs#L387), however, sends
   `incarnation: None`. The [consumer](../../src/ecs/triggers.rs#L1270) skips that
   event before reaching [the new guard](../../src/ecs/triggers.rs#L1306).
   The guard cannot be described as repairing this production path. This finding
   does not say the skipped event itself currently destroys the window.

Spec: 4 findings; most severe: handover contaminates other Spaces' layouts.

## Interpretation and verification

- The transparency proposal explicitly retains anchor, handover and geometric
  startup evidence inside one `reattach()` operation
  ([design lines 143–147](../research/tab-transparency-design-2026-09-19.md#L143)).
  It does not require deleting all old evidence. The earlier conversational
  explanation that treated deletion as the design's requirement was inaccurate.
  `reattach()` is still labeled a proposal; its absence is not counted above as
  failure to deliver an already accepted implementation.
- The research status itself needs consolidation: its guard section says Space
  settling protection is implemented, while its closing limitations still say
  that guard is missing. Current code has the guard. Keep historical claims
  labeled as superseded rather than presenting both as current.
- Replacing an existing `Window` via `insert` must not be confused with a
  `Remove<Window>` event. The rebind comment alone is not proof that the original
  column is recreated on every handover. Cross-Space insertion above does not
  depend on that assumption.
- `cargo test -p spool -- independent_windows::`: **15 passed**.
- `cargo test -p spool -- platform::notify::`: **14 passed**.
- Existing tests passing do not establish the missing invariants. No new tests
  or runtime-source edits were made in this review; no desktop actions or daemon
  restart were performed. Full-suite/Clippy checks were not rerun for this review.
- These are static implementation/documentation findings. They do not establish
  the exact triggering chain behind the previously observed Ghostty/Finder
  failures. The two axes intentionally retain overlapping findings.

Standards: 3 findings, worst is duplicate Space ownership. Spec: 4 findings,
worst is handover affecting unrelated Space layouts.
