# Anchor lineage: an entity inheriting chrome identity across the tab bar's collapse

> **Historical record — superseded policy (2026-09-20).**
> [ADR 0013](../adr/0013-space-handover-only-native-identity.md) now requires
> Space handover as the only cross-surface identity evidence. Anchor identity
> and geometric/publication replacement are removed, not retained as fallback.
> Implementation/acceptance claims below describe earlier versions; consult the
> current architecture and subsequent verification rather than treating them
> as current guarantees.


Research and design for the operator's proposal (2026-09-19): for a multi-tab
window, record its tab anchor and window facts while it has tabs, so that when it
degrades to a single tab the single-tab window inherits the anchor behaviour — and
the same in reverse.

This is **not a new design**. ADR 0012 already decided it:

> If the anchor reappears later, the same entity switches back to it, by the
> ordinary "same entity, new control target" rule.
> **An entity can outlive every native handle that identified it.**

The implementation shipped only the first half (dead anchor → fall back to the
window element). The "switches back" half was never built, and that is exactly the
gap the operator keeps hitting. This document measures what "reappears" can
actually mean, because the measurement contradicts the naive reading.

## Measurement: Ghostty, collapse and rebuild

Disposable instance (`open -na Ghostty.app`), driven with `ax_press` and Cmd+W so
the operator's own terminal was never touched. All values **[measured]**
2026-09-19.

| step | window `wid` | window `CFHash` | tabgroup `CFHash` | tabs |
| --- | --- | --- | --- | --- |
| start | 71770 | 1668274534 | 1668274630 | 3 |
| + new tab | 71780 | 1668274806 | 1668274630 | 4 |
| close | 71772 | 1668274582 | 1668274630 | 3 |
| close | 71771 | 1668274774 | 1668274630 | 2 |
| close | 71770 | 1668274534 | **absent** | 1 |
| + new tab | 71795 | 1668275782 | **1668275846** | 2 |

Two facts decide the whole design:

1. **The tabgroup hash is stable across tab switches** (`1668274630` throughout),
   which is why `27acdef` works for plain switching. The window `wid` and the
   window `CFHash` change on **every** tab change.
2. **Rebuilding the tab bar creates a brand-new object.** After collapsing to one
   tab and adding one back, the tabgroup hash is `1668275846`, not `1668274630`.
   The old object is gone for good.

So "the anchor reappears" can **not** mean "a matching hash comes back". Ghostty
never hands the same object out twice. Any implementation that waits for the old
hash will wait forever, which is precisely the bug: `retained_identity_match`
finds nothing, and the geometric bootstrap is blocked because the outgoing
surfaces are still presented.

### The presentation list does not withdraw

Measured CG surfaces for the same instance, base pid 29527:

```
71770  bounds={948x792 @ 1128,38}     ← from the 1-tab state
71771  bounds={948x792 @ 1128,38}     ← older
71772  bounds={948x792 @ 1128,38}     ← older
71780  bounds={948x792 @ 1128,38}     ← older
71795  bounds={1032x792 @ 8,38}       ← current
```

Every historical surface stays in the window server list, and the historical ones
share **bit-identical frames**. That is the second door closing: the bootstrap
requires `presented.contains(new) && !presented.contains(old)`, and it can never
hold here. It also independently confirms ADR 0012's rejection of geometry as a
grouping rule — these frames genuinely cannot tell the surfaces apart.

### Candidate durable keys

| candidate | survives collapse→rebuild? | distinguishes windows? |
| --- | --- | --- |
| tabgroup `CFHash` | **no** (new object: `1668286880` → `1668287344`) | yes, while alive |
| window `wid` | no (`71806` → `71807` → `71813`) | no (recycled per tab) |
| window element `CFHash` | no | no (surface generation) |
| `AXIdentifier` | yes | **no** — constant `TerminalWindowRestoration` for every Ghostty window |
| `AXDocument` | **yes** (§below) | yes for terminal-like apps |
| frame rectangle | yes | **no** — measured identical across surfaces |

`AXIdentifier` is a trap worth recording: it is stable and looks like an identity,
but it is a class constant here. It must not become a ladder layer.

### `AXDocument` measured across the full lifecycle

One disposable instance, driven through the operator's exact gesture
**[measured]**:

| stage | window `wid` | tabgroup `CFHash` | `AXDocument` |
| --- | --- | --- | --- |
| 2 tabs | 71806 | 1668286880 | `file:///Users/W/Workspace/Personal/spool/` |
| collapse to 1 tab | 71807 | **absent** | `file:///Users/W/Workspace/Personal/spool/` |
| rebuild (2 tabs) | 71813 | **1668287344** | `file:///Users/W/Workspace/Personal/spool/` |

`AXDocument` is the only measured attribute that is unchanged at every stage,
including the two moments that defeat every other key. It also differs between
instances with different working directories (`…/spool/` vs `…/nix/`), so it
distinguishes windows rather than merely surviving.

That makes it the corroborator layer 3 needs — with the caveat below, since it is
the terminal's working directory and is therefore application-supplied content,
not a window identity.


## Design

Add the missing half as a **lineage record** on the entity, not as a new identity
source.

### What is recorded

While an entity has a live anchor, retain `(anchor_hash, anchor_object)` as today,
plus the facts that can outlive it:

```
struct AnchorLineage {
    /// The live chrome object, while one is resolved.
    anchor: RetainedAnchor,            // unchanged: Unenumerated | Retained | Absent
    /// The hash this entity was last known by, kept after the object dies.
    last_identity: Option<WindowIncarnation>,
    /// Durable corroboration captured while the anchor was live.
    document: Option<String>,          // AXDocument, when advertised
    /// Whether an anchor was ever resolved for this entity.
    ever_anchored: bool,
}
```

`last_identity` is the crux, and it is exactly what ADR 0012 describes: "a
destroyed anchor keeps its cached hash only until a validation read invalidates
it, and no new candidate can carry that hash again". The implementation today
*discards* the hash at that moment (`invalidate_retained_anchor` clears it); the
design keeps it as a tombstone.

### How continuity is decided, in order

1. **Live anchor match** — unchanged (`retained_identity_match`). Wins outright.
   This is today's `27acdef` path and it stays first.
2. **Tombstone match** — the new candidate's `retained_identity` equals some
   entity's `last_identity`. This covers the anchor *reappearing* with a **new
   hash** only if the application reuses the hash, which Ghostty does not, so this
   layer is for applications that do.
3. **Corroborated replacement** — the new surface is claimed by an entity whose
   anchor is dead, **without** requiring withdrawal, when *all* of:
   - the entity's anchor was resolved at least once (`ever_anchored`), so this
     path can never fire for a window that never had chrome;
   - exactly one candidate entity is alive and unmatched;
   - the same pid, the same user Space;
   - a durable corroborator agrees, where one exists: equal `AXDocument`, or the
     window number appears in the entity's **own** prior observation history
     (not another entity's);
   - the rectangles are equal — necessary but, per the measurements above, never
     sufficient on its own.
4. **Else**: the geometric bootstrap exactly as today, then a new window.

Layer 3 is the one that closes the operator's case. It is deliberately narrower
than "group by geometry": it requires a prior anchor, a unique candidate, and a
corroborator, and it only ever runs *after* the two exact-match layers.

### Why this is not the rejected option

ADR 0012 rejected "group by geometry when no unique rule matches". Layer 3 is not
that: it demands an entity that **once had a chrome object**, a **unique**
unmatched candidate, and a durable corroborator. A window that never had an anchor
cannot reach it, so the rejection's motivating case — two unrelated
same-rectangle surfaces being merged — is unreachable. The measured
`same_frame_public_windows_are_never_automatically_grouped` and
`simultaneous_public_roots_do_not_guess_a_geometry_replacement` tests must keep
passing, and they are the acceptance gate for exactly this distinction.

### Where the record lives

`WindowOS` (`src/manager/windows.rs`) already owns `retained_anchor`; the lineage
extends that struct, and `WindowApi` gains no new call for layers 1–2.

`last_identity` must be written **inside** the existing
`retained_chrome_is_gone` branch of `represented_window_id`
(`src/manager/windows.rs`), which is the one place that observes the object dying.
That branch already holds the anchor in a local (`let root = match
anchor.get_attribute…`), so the hash is still computable there via
`ax_window_incarnation(&anchor)` — the tombstone has a source at exactly the
moment it is needed. `invalidate_retained_anchor()` currently clears the anchor
there; the lineage must record the hash **before** that call, and must not clear
the tombstone with it, or the evidence is destroyed at the instant it is created.

`AXDocument` is read where the fallback evidence is gathered
(`WindowEvidence::read_fallback_step`, `src/manager/windows.rs`), because that
path already does bounded per-candidate reads and the attribute is only needed for
layer 3. It is **not** read anywhere today — confirmed by grep — so this is new
plumbing, and it should stay on the fallback path rather than the hot admit path.

### Two-way inheritance

The operator's "反之同理" (and the reverse) is the same rule read backwards and
needs no second mechanism: an entity that currently has no anchor is matched to
its new anchor by layer 3 at the moment the tab bar reappears, after which layer 1
takes over permanently. That is ADR 0012's "the same entity switches back to it".

## Risks

- **Merging two real windows.** Layer 3's only hard discriminators are pid, Space,
  uniqueness and a corroborator. **Measured**: two Ghostty instances in different
  directories report different `AXDocument` (`…/spool/` vs `…/nix/`), but two
  windows whose tabs sit in the **same** directory report the **same**
  `AXDocument` — so the corroborator does not separate them. That case is
  plausible rather than exotic (two terminals open in one repository).
  Mitigations, to be combined: require the candidate count to be exactly one
  *and* unmatched; require the tombstone to be recent (the observed collapse
  window is seconds, so a bounded age is honest); and log every layer-3 adoption
  at WARN under a dedicated target so it is auditable after the fact.
- **`AXDocument` is per presented surface, not per window.** Measured: it is
  constant across tab switches within one window, because it reports the selected
  tab's directory. It is application-supplied *content*, not a window identity,
  and it must never be promoted to a ladder layer of its own — it is corroboration
  for a case that already required a prior anchor and a unique candidate.
- **`AXDocument` is not universal.** Terminal-like apps advertise it; a browser
  may not. Where it is absent, layer 3 rests on uniqueness + pid + Space + a
  prior anchor, which is weaker. The design must state that absence degrades
  confidence rather than silently weakening the rule.
- **Stale tombstone.** An entity may be kept alive by nothing but its tombstone.
  ADR 0012 accepts this ("a stale entity is possible until the window server
  confirms the window is gone") and requires the give-up path to warn.
- **This is the second attempt.** The first (the `27acdef` port) was verified only
  along `select-tab`, so it passed while the operator's gesture still failed. The
  acceptance test below is written against the operator's gesture, not mine.

## Acceptance

Unit, in `src/tests/independent_windows.rs`:

- `a_tab_bar_destroyed_then_rebuilt_does_not_add_a_column` — already written and
  currently `#[ignore]`d; it reproduces the defect and **fails today on both
  worktrees**. It is the gate for this design.
- A counterpart where the anchor is *replaced* by a new hash and continuity still
  holds (layer 2/3).
- A negative: two windows, one with a dead anchor, same rectangle, different
  `AXDocument` → must **not** merge.
- The two existing anti-geometry tests must keep passing unchanged.

Live, on the operator's desktop, because the mock cannot model a real
`AXTabGroup`:

1. Ghostty: collapse to one tab, add one back, switch tabs — the entity keeps its
   column and column id, and the column count does not change.
2. The same across a daemon restart.
3. Finder: `cmd+T` / close back to one tab / `cmd+T` — unchanged behaviour.
4. Safari: unchanged (its tab group is nested, so it never had an anchor).
5. Log audit: every layer-3 adoption names the window ids, and none occurs in the
   above runs.

## Open question for the operator

Layers 1 and 2 are uncontroversial. **Layer 3 is a judgement call**: it is the
only layer that closes the measured case, and it is also the layer that relaxes a
guard ADR 0012 deliberately put there. The alternative is to accept that a
collapse-rebuild adds a column until the application is restarted, which is
honest but is the behaviour being reported as a bug.

Recommendation: implement layers 1–2 plus layer 3 restricted to
`ever_anchored && unique_unmatched_candidate && same_pid && same_space &&
(equal document OR prior self-observed window number)`, with WARN logging on every
adoption, then re-run the operator's gesture before claiming it fixed — the
mistake to avoid repeating is calling it fixed on the strength of my own test
alone.
