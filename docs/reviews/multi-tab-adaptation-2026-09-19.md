# Multi-tab window adaptation: Safari, Finder, Ghostty

Date: 2026-09-19. Companion to the [window management live
test](window-management-live-test-2026-09-19.md). Question: how do applications
that expose native tabs adapt when the published AX window changes under Spool?

Method: drive tab changes through the repository's own read-only probes
(`ax_element_tree.m` to read the tree, `ax_press.m select-tab` to actuate) and
sample the daemon through the resource CLI. All numbers are **[measured]** on
this machine unless marked **[code]**.

## The three structures differ — corrected

An earlier draft of this note claimed Ghostty publishes no tab group and that its
tab path was therefore untested. **That was wrong**, and the error is worth
recording because it caused a real defect to be dismissed. The window was
inspected while it had a single tab; Ghostty creates the `AXTabGroup` lazily, so
the anchor was legitimately absent at that moment. With four tabs open the group
exists and is a **direct** child:

```
AXWindow/AXStandardWindow  wid=71367
  AXGroup/AXHostingView
  AXTabGroup  Title=tab bar  Description=Tab bar, 4 tabs.   ← direct child
  AXGroup/AXHostingView
```

Measured structure, with each app holding multiple tabs:

| app | direct `AXTabGroup` | where the group sits |
| --- | --- | --- |
| Finder | **1** | direct child |
| Ghostty | **1** | direct child |
| Safari | **0** | grandchild: window → `AXSplitGroup` → `AXTabGroup` |

`direct_presentation_anchor` **[code]** filters enumerated children for
`role == "AXTabGroup"`, so Safari resolves to "no anchor" and
`represented_window_id` returns the window's own id. Measured, that fallback was
correct for Safari: its published id did **not** change across tab switches (only
the title did), so nothing needed tracking.

## CORRECTION (later the same day): the defect is NOT fixed

Everything below that claims the retained-anchor port closed this defect is
**wrong**. The operator reported "问题还是存在", and that report is correct.

My verification was invalid: I only exercised `ax_press select-tab`, which
switches tabs **while the tab group stays alive**. The operator's gesture is
different and is the one that breaks — **collapse Ghostty to a single tab, then
add a tab again**. Collapsing the tab bar destroys the `AXTabGroup` the
application handed out (the `-25202` in the daemon log), and the anchor that
`27acdef` relies on is gone at exactly the moment the new surface appears.

Reproduced as a unit test, `a_tab_bar_destroyed_then_rebuilt_does_not_add_a_column`
(`src/tests/independent_windows.rs`, currently `#[ignore]`d as the acceptance test
for the open defect):

```
assertion `left == right` failed: the window keeps its entity after its tab bar is destroyed and rebuilt
  left: 61v0      ← a NEW entity
 right: 60v0      ← the original entity
```

**The same test fails on `main` (`8557b66`)** with the identical assertion, after
applying it there and reverting. So this is not a porting error: the retained
anchor alone does not close this case, and `main` ships the same gap.

### Why the anchor cannot close it

`replacement_source` has two ways to match a changed root to an existing window:

1. `retained_identity_match` — needs a live chrome object. **Gone** after the
   collapse, so it cannot fire.
2. The geometric bootstrap — needs
   `presented.contains(new) && !presented.contains(old)`, i.e. the outgoing
   surface must have **withdrawn from the presentation list**. Ghostty keeps the
   outgoing surface presented, so this guard never holds either.

With both doors shut, the new surface is admitted as a second window: one entity
keeps the old column and a new entity takes another, which is the visible jump.

The withdrawal requirement exists for a good reason — it is what makes the
bootstrap a *one-to-one* transition instead of a guess. The open question is what
replaces it when the chrome object is dead and the outgoing surface is still
presented: the window number is documented as a candidate, not an identity, and
ADR 0012 measured two distinct surfaces sharing one rectangle, so geometry alone
cannot be promoted either.

### Verification of the port itself (still valid, narrower claim)

The port is byte-equivalent to `27acdef` across all four files it touched
(`windows.rs`, `triggers.rs`, `mocks.rs`, `independent_windows.rs`), and it does
fix the case it was written for: `select-tab` switching holds one column, and
`a_retained_chrome_identity_outranks_ambiguous_publication_evidence` fails
without it. Those claims stand. The claim that it fixed *the operator's* defect
does not.

### The lesson

A fix verified only along the axis I chose is not verified. The operator's manual
test is what caught this, twice.

---

### Superseded section (kept for the record)

## Defect: a Ghostty tab switch jumps the window to a new column (fixed)

Reported by the operator as "the window jumps to another column when switching
tabs", and reproduced deterministically. On the `cowfish` worktree with Ghostty
holding four tabs, the operator's own capture showed the state *settled*, not
transient — both ids held a column before and after:

```
col5 id=9 w=1022 windows=[71367 avail=true visible=false]   ← live window, NEW column
col6 id=8 w=1022 windows=[70452 avail=false visible=true]   ← stale id, ORIGINAL column
```

`70452` was gone from `AXWindows` (the probe listed only `71367`) yet Spool still
drove it, parking it off-screen at `x=-894`. The live window had been **inserted
mid-strip in a freshly created column**, which is the visible jump.

### Root cause

Two independent faults in the same seam:

1. **The anchor was read once and never re-resolved.** `presentation_anchor` was a
   `OnceLock<Option<...>>`, and `OnceLock::set(None)` makes `get()` return
   `Some(&None)` — verified: `is_none()` is then `false`. A window first seen with
   one tab (Ghostty creates its `AXTabGroup` lazily; Finder collapses it) caches
   "no anchor" permanently, so `represented_window_id` returned `self.id` forever
   and the changed root could never be matched to the existing entity.
2. **The anchor was not usable as identity at all.** There was no
   `retained_identity`, so `replacement_source` had only the geometric bootstrap
   path, whose guard requires the previous id to be **absent from the presented
   list** (`!ids.contains(&previous.id())`). Ghostty keeps the outgoing surface
   alive in the CG list, so that condition never held and the new id was admitted
   as a brand-new window.

### Fix

Ported from `main`'s `27acdef` (see ADR 0012), which is the fix for exactly this:

- `RetainedAnchor::{Unenumerated, Retained, Absent}` behind an `RwLock`, replacing
  the `OnceLock`. `retained_anchor()` re-enumerates when unresolved;
  `invalidate_retained_anchor()` drops a destroyed object so it is re-read — the
  object may come back, and a set-once cache would park the window's geometry
  commits for the rest of the session once it died.
- `WindowApi::retained_identity()` — the retained chrome object's `CFHash`, which
  survives a native tab change while the published root does not.
- `retained_identity_match()` in `replacement_source`, consulted **before** the
  geometric bootstrap, so the application's own chrome object names the window
  rather than a rectangle two surfaces may share.
- `retained_chrome_is_gone()` — only `kAXErrorInvalidUIElement` (object destroyed)
  falls back to the window element; `kAXErrorCannotComplete` (busy or exited)
  stays unresolved, because writing through the wrong element is worse than
  waiting.

The geometric bootstrap path was extracted to `bootstrap_replacement` to keep
`replacement_source` within clippy's line budget without an `allow`.

### Verification

`cargo test -p spool` 1177 passed / 0 failed (was 1174; +3 tests). Workspace gate
green; `cargo fmt` and `cargo clippy --all-targets` clean.

Two ported tests fail without the call — proven by deleting the
`retained_identity` branch and re-running:

```
a_retained_chrome_identity_outranks_ambiguous_publication_evidence ... FAILED
  assertion `left == right` failed: the retained chrome identity names the window, not the rectangle
```

Live, on the rebuilt binary, ten consecutive `ax_press select-tab` switches while
Ghostty held four tabs:

```
switch  1 -> tab 2: columns=8 entries=1 ghostty=[71365@col8:id8]
switch  2 -> tab 3: columns=8 entries=1 ghostty=[71367@col8:id8]
...
switch 10 -> tab 3: columns=8 entries=1 ghostty=[71367@col8:id8]
PASS=10 FAIL=0
```

The window number cycles through `71361/71365/71367` while the entity keeps
`col8`, column id `8` and width `1022`, and there is always exactly one tracked
Ghostty entry. Before the fix the same switches produced a second column.

## What to conclude

- **Defect confirmed and fixed**: a Ghostty (or any app that keeps the outgoing
  surface alive) tab switch created a new column and left the old entity behind.
- **Safari's nested tab group is a genuine structural difference but not a
  defect here**: its published id stays stable across tab switches (only the title
  moves), so the fail-open "no anchor" path — which still applies to Safari, since
  `direct_presentation_anchor` reads direct children only — gave the right answer
  in every run measured.
- The `OnceLock` half of the fault is **not mock-observable** (the mock never
  resolves a real anchor), so it is covered by live verification only; the unit
  test covering it is `only_a_destroyed_retained_object_falls_back_to_the_window_itself`.
- An earlier draft of this note reported Ghostty as "unverified" and the duplicate
  as "observed once, not reproduced". Both were wrong: Ghostty does publish a
  direct tab group, and the state is stable and reachable. The operator's manual
  test is what corrected it.

