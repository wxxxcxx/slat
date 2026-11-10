# Independent Review — Displaced Tiled Window Restoration (Lane A vs Lane B)

Reviewer: dispatched worker `task_c09f0fa4e0a1`
Baseline commit for both lanes: `54c7c3f` ("Archive this round's implementation and review reports in the repo")
Review date: 2026-11-10

| | Lane A | Lane B |
| :--- | :--- | :--- |
| Commit | `98303f3c8cefbc57f5cced861440fad3eb98c1e1` | `40be5e03819353ed7ac4340a7bcbe5eae0f8ca1d` |
| Worktree | `/Users/W/.orca/workspaces/spool/restore-drag-a` | `/Users/W/.orca/workspaces/spool/restore-drag-b` |
| Report | `/tmp/report-restore-drag-a.md` | `/tmp/report-restore-drag-b.md` |
| Diff size | 3 files, +170 / −8 | 8 files, +372 / −9 |
| `swift build` | OK | OK |
| `swift test` | **301 tests / 22 suites pass** (independently re-run) | **307 tests / 24 suites pass** (independently re-run) |

Both worktrees were left byte-identical to their commits. Every instrumented experiment below was
reverted, `git status --porcelain` is empty in `restore-drag-a`, `restore-drag-b` and `review-drag`,
and both suites were re-run after reverting to confirm 301 / 307 green.

---

## 0. Executive verdict

**Lane B is the base winner.** Its production behavior is identical to Lane A's (both make the 0.3s
tick lay out unconditionally), but Lane B additionally removes ~0.5 ms/tick of needless AppKit
`setFrame` work on the overlay windows, and its tests never construct a real `TilingCoordinator` —
which matters because Lane A's tests *can move the developer's real windows* on a normal desktop
(demonstrated below, §4.3).

Neither lane fixes the real risk of this change: making the layout pass unconditional turns a cost
that used to be paid on membership changes into a **continuous main-thread cost of 3.5–18 ms per
0.3 s tick**, dominated by one full `CGWindowListCopyWindowInfo` enumeration per leaf. That is a
pre-existing defect in `LayoutApplier`, but these commits are what make it run at 3.33 Hz forever.
See §2.4 and §5 items 1–4.

---

## 1. Defect resolution

Both lanes fix the reported defect, and they do it with the same semantics.

Lane A, `Sources/SpoolCore/TilingCoordinator.swift:283-286`:

```swift
applyLayout()
if !membershipChanged {
    checkAndUpdateFocus()
}
```

Lane B, `Sources/SpoolCore/TilingCoordinator.swift:277` + `Sources/SpoolCore/Runtime/SyncTick.swift:52-54`:

```swift
SyncTick.run(afterReconciling: membershipChanged, on: self)
// steps(afterReconciling:) == membershipChanged ? [.layout] : [.layout, .focusCheck]
```

- Layout pass: **unconditional** in both. A displaced tiled window is therefore re-evaluated by
  `LayoutApplier.needsApply` on every tick, which reads the live frame through Accessibility and
  writes the frame back when it drifted more than `frameTolerance = 1.0` pt. Defect fixed in both.
- Focus re-check: **still conditional on `!membershipChanged`** in both. Neither lane changed that
  behavior, so neither introduces a focus-policy regression.
- Guards: `guard isEnabled, !dragToSwap.isDragging, !geometry.isSettling else { return }` and the
  Space-change branch are byte-identical to the baseline in both lanes.
- Floats: untouched in both. Floats are not in `ContainerTree`; `tree.allLeaves()` never yields one.
- `LayoutApplier.swift` is unmodified in both lanes (`git diff 54c7c3f HEAD -- Sources/SpoolCore/Layout/`
  is empty for A; B touches no layout file either).

**Not verified by me:** an end-to-end, real-window demonstration (drag a real tiled window, watch it
snap back within 0.3 s). That would mean moving the reviewer's live Orca/Zed windows. I verified the
decision function and the call site by test and by mutation, not by moving a real window.

So: **tie on defect resolution.** All differences are in cost, test hygiene and structure.

---

## 2. Performance and overhead — the critical dimension

The loop is 0.3 s, i.e. **3.33 ticks per second, continuously, forever**, on `@MainActor`.

### 2.1 What the extra pass costs per tick (measured, not estimated)

Measured on this machine, inside `swift test` (main actor), `SpoolKit` / `SpoolCore` release-equivalent
debug build, 100–300 iterations after warmup, medians of repeated runs.

Per-component costs, per leaf, per pass:

| Component | Cost / call | Notes |
| :--- | ---: | :--- |
| `SpoolKit.findWindow(by:)` | **2.79 – 2.92 ms** | full `CGWindowListCopyWindowInfo([.optionAll])`, 167 entries here, `Window` built for every entry including `NSRunningApplication` name lookups |
| `window.limits` | 0.21 ms | SkyLight `SLSWindowIteratorGetConstraints` + up to 2 AX reads (`AXMinSize`, `AXMaxSize`) |
| live frame read (`position` + `size`) | 0.08 – 0.09 ms | 2 AX round trips |
| bare `CGWindowListCopyWindowInfo([.optionAll])` | 1.77 – 1.90 ms | the floor of the `findWindow` cost |
| bare `CGWindowListCopyWindowInfo([.optionOnScreenOnly])` | 0.21 – 0.23 ms | 8× cheaper than `.optionAll` |

Whole `applyLayout()` cost, measured by calling the real `TilingCoordinator.applyLayout()` with
synthetic leaf IDs in a real tree:

| Leaves in tree | `applyLayout()` per pass | Continuous cost at 3.33 Hz |
| ---: | ---: | ---: |
| 0 | 0.11 ms | 0.4 ms/s |
| 1 | 3.52 ms | 11.7 ms/s |
| 2 | 6.42 – 6.79 ms | ~22 ms/s |
| 3 | 9.87 – 10.63 ms | ~35 ms/s |
| 5 | 18.06 ms | 60.2 ms/s |

For a normal 5-window desktop this is **≈ 60 ms of main-thread time per second, forever** — about 6 %
of one core, plus 5 full window-list enumerations and ~15 Accessibility round trips per tick.

This is not caused by either lane's *new* code. It is `LayoutApplier.apply`'s existing shape
(per-leaf `findWindow` + per-leaf `limits` + per-leaf live frame read). What the two lanes change is
the *frequency*: before this fix the pass ran on membership change only (a few times per session);
now it runs 3.33 times per second for the lifetime of the daemon.

Both reports understate this:
- Lane A's report §1.3 claims "无额外重绘开销" (no extra redraw overhead) and justifies it purely with
  `needsApply` skipping writes. True about *writes*. It says nothing about the reads and the
  enumeration, which are the actual cost.
- Lane B's report correctly says `needsApply` keeps the pass "free of writes", and correctly scopes
  its overlay mitigation — but does not quantify the pass itself either.

### 2.2 Does Lane A cause overlay churn? Yes, measurably.

`applyLayout()` always ends with `focus.updateBackdrop(config:)` and
`splitHandles.update(layouts:root:config:)`. Both overlay windows run `setFrame(display: true, animate: false)`
unconditionally in the baseline and in Lane A, and `SplitHandleOverlay.update` additionally
`removeTrackingArea` + `addTrackingArea` on every call.

Direct measurement of one identical-rectangle placement:

| Call | Lane A | Lane B |
| :--- | ---: | ---: |
| `FocusBackdropWindow.update(containerRect:config:)`, same rect, 100 calls | **0.3018 ms/call** | **0.0003 ms/call** |
| `SplitHandleOverlay.update(gapRect:)`, same gap, 100 calls | **0.1745 ms/call** | **0.0002 ms/call** |

Placement counts over 30 consecutive `applyLayout()` passes on a 3-leaf dwindle tree with a tiling
focus owner (instrumented counters, reverted afterwards):

| | placements / 30 passes | per tick |
| :--- | ---: | ---: |
| Lane A — split handles | **60** | **2.0** |
| Lane A — backdrop | 0 * | 0 * |
| Lane B — split handles | **2** | 0.067 (first pass only) |
| Lane B — backdrop | 0 * | 0 * |

\* The backdrop count is 0 on this machine in both lanes because `FocusBackdrop.update` short-circuits
at its "current Space is a native FullScreen Space" rule (`AXFullScreen == true` for both live windows
here). The 0.3018 ms figure above comes from calling `FocusBackdropWindow.update` directly, so it
represents what a normal desktop pays, not what this machine paid.

So Lane A's claim of "no extra redraw" is wrong in the concrete case it names: **2 split-handle
`setFrame(display: true)` calls per tick**, each forcing the overlay window to redisplay, plus a
tracking-area tear-down/rebuild. ≈ 0.35 ms per tick (plus a backdrop `setFrame` of ≈ 0.30 ms on a
non-fullscreen desktop) is spent re-placing overlay windows that did not move.

Note for accuracy: the tracking-area rebuild itself is cheap — `removeTrackingArea` + `addTrackingArea`
measured **0.0024 ms**. The cost is `NSWindow.setFrame(display: true)`, not the tracking area. Lane B's
report/changelog says "rebuilding a split handle's tracking area three times a second" is what the skip
prevents; the dominant saving is actually the `setFrame`. Minor misattribution, correct conclusion.

### 2.3 Does Lane B's `OverlayPlacement` mitigate it? Yes, completely, for the overlay half.

With `OverlayPlacement.needsPlacing(current:isVisible:next:)` consulted by both windows, an overlay that
is already visible at the requested rectangle returns in 0.0002–0.0003 ms. Measured effect on the same
30-pass experiment: **60 → 2 placements** (only the first pass places; the 2nd of the 2 is the second
handle being created on the first pass). Hot path cost drops by ~99.9 %.

Lane B did **not** mitigate the per-leaf `findWindow` / `limits` / live-frame read cost, which is the
larger half (§2.1). Neither lane does.

### 2.4 Residual hazards both lanes inherit (equal, but now permanent)

1. **A hung application can stall the main thread inside a tick.** Nothing in the repo calls
   `AXUIElementSetMessagingTimeout` (verified: no occurrences in `Sources/`). Every tick now performs
   ~3 AX round trips per window against third-party apps. Under the default messaging timeout a
   beachballing app can block a tick for seconds, 3.33 times per second.
2. **Windows that refuse position writes get a write storm.** `Window.setFrame` is unconditional in
   step 2 (`try resize(to: frame.size, ...)`), and `LayoutApplier.apply` records the effect even when the
   write threw (`try? window.setFrame(...)`). For a window whose `AXPosition` is not settable — measured
   `posSettable = false` on both live windows here — `needsApply` stays `true` forever, so every tick
   issues move (fails) + resize + move (fails): **~2 AXSize writes per tick, forever**, on a window that
   cannot be restored. Before this change that happened only on membership change.
3. **A title-bar drag becomes a tug-of-war.** `dragToSwap.isDragging` only tracks drags of *Spool's own
   proxy* windows (`DragToSwap.dragChanged`). A real tiled window dragged by its title bar has no
   equivalent flag (no `AXObserver`, no `pressedMouseButtons` check anywhere in `Sources/`). So the tick
   will pull the window back *while the user is still holding the mouse button*, every 0.3 s, until
   mouse-up. That is the intended fix (spec §4.5 in B), but the interaction is "the window yanks itself
   out from under the cursor 3 times a second", not "the window is restored after the drag".

---

## 3. Architecture and cleanliness

### 3.1 Structure of the two changes

**Lane A** changes the tick to two statements and adds three test-only members to a production
`public final class`:

```swift
// TilingCoordinator.swift:39-49 (production file)
internal var onApplyLayout: (() -> Void)?
internal var membershipReconciler: (() -> Bool)?
internal func setDragToSwapActiveForTesting(_ active: Bool) { dragToSwap.isDragging = active }
```

plus `DragToSwap.isDragging` widened `private(set)` → `internal(set)` (`DragToSwap.swift:26`), plus
`TilingCoordinator.syncWindows()` widened `private` → `internal` (`TilingCoordinator.swift:267`).

Five encapsulation widenings, one of which — `membershipReconciler` — **replaces a production call**
(`model.reconcileMembership()`) when set. Nothing in the shipped code sets it, so it is inert today, but
it is a live override switch for a core reconciliation step sitting in the class users' bugs will be
filed against.

**Lane B** adds two new production types and one conformance, and widens nothing:

- `Sources/SpoolCore/Runtime/SyncTick.swift` (69 lines): `protocol SyncTickRunner: AnyObject` with
  `applyLayout()` and `checkAndUpdateFocus(fromClick:)`, plus `enum SyncTick` with `Step`, `steps(afterReconciling:)`
  and `run(afterReconciling:on:)`.
- `TilingCoordinator: SyncTickRunner` — both protocol members are **already** `public` commands of the
  coordinator (`applyLayout()`, `checkAndUpdateFocus(fromClick:)`), so the conformance adds no
  pass-through method and no new surface.
- `Sources/SpoolCore/UI/OverlayPlacement.swift` (27 lines): a free function over domain values, used by
  two windows that would otherwise duplicate the rule.
- `syncWindows()` stays `private`.

Against AGENTS.md §1.1: is `SyncTick` a Middle Man? It forwards two calls and holds no state. By the
letter that looks like Middle Man (Fowler, *Refactoring*). The counter-argument Lane B's report makes is
correct: it replaces the same two-line forward that was already in the coordinator, and it is the only
place the *order* can be asserted. It owns a rule (the step list), not a pass-through. `SyncTickRunner`'s
two methods are both pre-existing `public` commands, so no Feature Envy either (it reads no fields of the
runner). `OverlayPlacement` is a shared rule with two clients — the textbook justification for a free
function rather than a method on either window.

Lane A's `onApplyLayout` is a *third* instance of the same idea done with a closure hook, but it observes
one call instead of encoding a rule, and it has to live on the production class.

**Structural verdict: B.** Same behavior, no production override switches, one new protocol whose only
implementation is an existing class, one shared predicate instead of two copies, and a docs update
(`docs/DESIGN_SPEC.md` §4.5) that records the rule. Lane A ships no spec change; its §4.5 equivalent
exists only in its report.

### 3.2 Lane B's source-reading test — brittle or acceptable?

`Tests/SpoolKitTests/SyncTickTests.swift:128-172` locates `TilingCoordinator.swift` by walking up from
`#filePath`, brace-matches `private func syncWindows() {`, and asserts:
(a) the body contains `SyncTick.run(afterReconciling: membershipChanged, on: self)`, and
(b) the body contains neither `applyLayout()` nor `checkAndUpdateFocus()`.

Assessment: **acceptable as a stopgap, and correctly justified in the code comment — but it is the
weakest part of Lane B and it should not survive the merge.**

Facts established by mutation (independent of Lane B's own M6):

- Reverting the call site to `if membershipChanged { applyLayout() } else { checkAndUpdateFocus(fromClick: false) }`
  → **caught**, 2 issues, and only by this test. So it does close a real hole (§4.2).
- The test hard-codes `private func syncWindows() {`. If a future change makes the method `internal`
  (exactly what Lane A did, for exactly this reason), the test fails with
  `syncWindows must exist in TilingCoordinator.swift` — a false alarm about a harmless change.
- It also forbids any literal `applyLayout()` in that body, which would false-alarm on a future
  `applyLayout(); SyncTick.run(...)` (e.g. a pre-pass before the step list).

Brittleness is real, but the failure mode is a loud, deterministic test failure on refactor — not a
silent pass. Given that the alternative was zero coverage of the call site, the trade is defensible.
The right fix is to remove the need for it, not to delete it (see §5 item 7).

---

## 4. Test quality, coverage and mutation resilience

I ran my own mutation round on both lanes (single mutation, full suite, revert, re-verify green).

### 4.1 Lane A — `LayoutSkipTests.swift` (6 new tests)

| # | Mutation | Result | Caught by |
| :--- | :--- | :--- | :--- |
| A1 | `syncWindows` back to `if/else` (**the defect**) | **caught** (2 failing tests) | `syncWindowsAppliesLayoutWhenMembershipUnchanged`, `syncWindowsSuppressedByGuards` |
| A2 | delete the `checkAndUpdateFocus()` call entirely | **NOT caught** (301 pass) | — |
| A3 | `applyLayout()` twice per tick | **caught** (3 failures) | all three `syncWindows*` tests |
| A4 | drop `!dragToSwap.isDragging` from the guard | **caught** (1 failure) | `syncWindowsSuppressedByGuards` |
| A6 | call `checkAndUpdateFocus()` on *every* tick | **NOT caught** (301 pass) | — |

Strengths: A1 and A3 are exactly the right pair (defect + over-application), and A calls the **real**
`syncWindows()`, so the guards and the real `applyLayout()` are exercised, not a stand-in.
Weaknesses: the focus re-check is unguarded in both directions (A2, A6). A future "let's re-check focus
every tick" change — which would double the focus work per tick and could fight the 600 ms manual-focus
grace period — passes silently.

### 4.2 Lane B — `SyncTickTests.swift` (7) + `OverlayPlacementTests.swift` (5)

| # | Mutation | Result | Caught by |
| :--- | :--- | :--- | :--- |
| B1 | `steps(false) = [.layout]` | **caught** (3 issues) | `unchangedMembershipStillLaysOut`, `focusCheckIsNotAClick` |
| B2 | remove `!dragToSwap.isDragging, !geometry.isSettling` from `syncWindows`' guard | **NOT caught** (307 pass) | — |
| B4 | `run` performs only `.layout` | **caught** (2 failures) | `unchangedMembershipStillLaysOut`, `focusCheckIsNotAClick` |
| B5 | coordinator reverts to `if/else` (report's M6) | **caught** (2 issues) | `coordinatorTickDelegatesToSyncTick` |
| B6 | `steps` = `[.layout, .focusCheck]` always | **caught** (2 issues) | `changedMembershipLaysOut` |
| B7 | `needsPlacing` → always `true` | **caught** (1 issue) | `unchangedVisibleOverlaySkips` |
| B8 | `needsPlacing` ignores `isVisible` | **caught** (1 issue) | `hiddenOverlayIsPlaced` |
| B9 | **delete the `needsPlacing` guard from `SplitHandleOverlay.update`** | **NOT caught** (307 pass) | — |
| B10 | **delete the `needsPlacing` guard from `FocusBackdropWindow.update`** | **NOT caught** (307 pass) | — |

Strengths: the step list is pinned in **content, order and cardinality**; the click-path flag is pinned;
the call site is pinned; the overlay predicate is pinned on all four branches including the
"1 pt counts" boundary. `SyncTick.steps` assertions are strong: `== [.layout, .focusCheck]` catches
omission, addition, reordering and duplication in one line.
Weaknesses:
- B2: **the tick's three guards have no test at all.** Deleting `!dragToSwap.isDragging` and
  `!geometry.isSettling` leaves all 307 green. These are the guards that stop the tick from laying out
  mid-drag and mid-float-settle — precisely the paths this change makes hot.
- B9/B10: **the wiring is untested.** `OverlayPlacementTests` tests the pure predicate; deleting the
  guard from either window (i.e. removing the mitigation entirely while leaving the rule and its tests
  intact) is silent. Lane B's report claims the overlay skip is what makes the extra pass affordable, and
  the tests do not defend that claim at the integration point.

### 4.3 Test isolation — this is Lane A's most serious problem

Lane A's three `syncWindows*` tests construct `TilingCoordinator()` and, in `syncWindowsSuppressedByGuards`,
call `toggleEnabled()` **twice**. `toggleEnabled()` → `retileAll()` → `WindowModel.retile()` →
`SpoolKit.visibleWindows()` → `managed.isManaged` → real tiled tree → `applyLayout()` → real
`AXPosition`/`AXSize` writes on whatever windows are on the tester's desktop.

On this machine it happened to be harmless: both live windows (Orca `id=97`, Zed `id=81`) report
`AXFullScreen == true` (verified directly: `AXFullScreen` returns `1`), and `ManagedWindows.isManaged`
excludes fullscreen windows, so the tree stayed empty.

Proof that this is a machine-dependent accident, not a guarantee: I removed the one clause
`if window.isMinimized || window.isFullScreen { return false }` from `ManagedWindows.isManaged`
(a change unrelated to this task) and re-ran the same test body:

```
WRITE after disable: 0 setFrame calls
WRITE after enable: 2 setFrame calls      <- real windows 97 and 81 got setFrame()
WRITE tree now: [97, 81]
```

So: **on a normal desktop (no fullscreen windows), `swift test` on Lane A moves the developer's real
windows.** A test suite for a window manager must not do that. (For completeness: `AXIsProcessTrusted()`
is `true` in the test process here, so the writes would actually land.)

Lane B constructs no coordinator in any test; its fixtures are `RecordingRunner` and two `Rect` values.
Zero real-window exposure.

### 4.4 Test verdict

- Detection of the defect itself: **tie** (both catch the regression).
- Breadth of covered behavior: **B** (step content/order/count/click-flag/call-site/overlay rule) vs
  A (defect, over-application, guards).
- Real-window safety: **B**, decisively.
- Each lane's suite would let the *other* lane's core mechanism be deleted silently: A's suite never
  looks at overlays (there is nothing to look at); B's suite never looks at the tick's guards.

---

## 5. Concrete improvement list before merging to `main`

Ordered by value. Items 1–4 apply to whichever lane ships (they are inherited, not lane-specific).

1. **Enumerate the window list once per tick, not once per leaf.**
   `LayoutApplier.apply` calls `SpoolKit.findWindow(by:)` per leaf, and that is a full
   `CGWindowListCopyWindowInfo([.optionAll])` (measured 2.79–2.92 ms, 167 entries). At 5 windows that is
   ~14 ms of the ~18 ms pass. Pass an `[WindowID: Window]` map into `apply` (built from the enumeration
   `reconcileMembership()` already performs in the same tick, or from one `.optionOnScreenOnly` call at
   0.21 ms), and the pass drops by roughly 4–8×. This is the single highest-value change and it is
   *required* by this commit's new frequency, not optional polish.
2. **Add a per-window failure backoff.** A window whose `AXPosition` is not settable currently gets
   move/resize/move every tick forever (§2.4 item 2). Record "restore attempted, live frame unchanged"
   per window and skip for N ticks; and/or skip windows where `isMovable == false`. Verified on this
   machine that non-settable positions exist (`posSettable=false` for both live windows).
3. **Set `AXUIElementSetMessagingTimeout` (e.g. 0.1–0.25 s) on the `AXUIElement`s the pass touches.**
   Today no timeout is set anywhere in `Sources/`. At 3.33 Hz, a single beachballing app can otherwise
   stall the main actor inside a tick.
4. **Suppress the pull-back while a mouse button is down.** `NSEvent.pressedMouseButtons != 0` (or
   `CGEventSource.buttonState(.combinedSessionState, button: .left)`) in the tick's guard. Without it the
   title-bar drag is a 3.33 Hz tug-of-war (§2.4 item 3). Both lanes have this.
5. **Close Lane B's two guard gaps.** Give the tick's `isEnabled` / `dragToSwap.isDragging` /
   `geometry.isSettling` guard a test. That requires the seam in item 7; with it, the source-reading test
   can also go.
6. **Close Lane B's wiring gap.** One test per window that calls `update` twice with an identical rect
   and asserts the `NSWindow` frame was not written the second time (e.g. a test hook exposing
   `placedRect` / a `placementCount`, or comparing `window.frame` before/after). Deleting the guard in
   `FocusBackdropWindow` / `SplitHandleOverlay` is currently silent (§4.2 B9/B10).
7. **Replace the source-reading test with a real seam.** Extract the Space probe behind a provider
   (`var spaceChangeProvider: () -> SpaceID?` set in `init`, defaulting to `model.pendingSpaceChange`),
   or make `syncWindows()` call an internal `performTick(spaceChange:membershipChanged:)` taking the two
   already-resolved values. Then the tick is callable from a test with no desktop, no permissions and no
   real windows — which is what Lane A tried to achieve with `internal syncWindows()` but paid for with
   production hooks and real-window exposure.
8. **Make `OverlayPlacement`'s cache key display-reconfiguration-safe.** Both windows compare the domain
   `Rect` and then convert using `NSScreen.screens.first.frame.height`. If the primary screen's height
   changes while the domain rect does not (display arrangement/resolution edit that leaves
   `ScreenBounds.current` — which reads `NSScreen.`**`main`** — unchanged), the overlay is left at a stale
   AppKit Y. Cheap fix: cache the `NSRect` actually applied (or `(rect, primaryHeight)`) and compare that.
9. **Note for the product, not a code fix:** after this change users can no longer drag a tiled window
   anywhere — it snaps back within 0.3 s. `docs/DESIGN_SPEC.md` §4.4 still promises "drag the title bar
   to swap containers", and that is not implemented for real windows (only for proxy windows, via
   `DragToSwap`). This commit makes that gap user-visible. Worth a BACKLOG entry.

### What to take from the losing lane

From **Lane A → Lane B**:
- The *idea* of testing the real call site (guards included) rather than a stand-in. Do it with item 7's
  seam, not with A's production hooks.
- Nothing else. Do **not** backport `onApplyLayout`, `membershipReconciler`,
  `setDragToSwapActiveForTesting`, `syncWindows` → `internal`, or `isDragging` → `internal(set)`.

From **Lane B → (if A were chosen)**: `OverlayPlacement` + both window guards, `SyncTick`, and the
`DESIGN_SPEC.md` §4.5 entry would all have to come across, which is most of B. That is the practical
reason B is the base: the parts of B worth keeping are the parts that make the unconditional pass
affordable and its order testable.

---

## 6. Answers to the five review objectives

1. **Defect resolution** — Both fix it, identically and correctly: unconditional layout pass, unchanged
   guards, unchanged focus policy, floats untouched, `LayoutApplier` untouched. Tie. Not verified by
   moving a real window.
2. **Performance** — Lane A leaves measurable churn: 2 `SplitHandleOverlay.setFrame(display: true)` +
   tracking-area rebuild per tick (0.1745 ms each) and 1 backdrop `setFrame` per tick (0.3018 ms) on a
   non-fullscreen desktop — ≈ 0.35–0.65 ms/tick of pure waste, forever. Lane B's `OverlayPlacement`
   eliminates it (60 → 2 placements over 30 passes; 0.0002–0.0003 ms per skipped call). **Neither** lane
   addresses the dominant cost: ~3.5 ms per leaf per pass (2.8 ms of it a full window-list enumeration),
   i.e. ≈ 60 ms/s of main-thread time at 5 windows. That must be fixed before merge (items 1–4).
3. **Architecture** — Lane A: 3 test-only members on a production class, one of which overrides a core
   call, plus 2 access widenings. Lane B: `SyncTick` + `SyncTickRunner` (2 members, both already
   `public` commands) + `OverlayPlacement` (shared rule, 2 clients) + a spec entry, zero widening.
   **B.** The source-reading test is brittle in a harmless way (loud failure on rename/visibility change,
   forbids a bare `applyLayout()` in that body) and is correctly justified as a stopgap; replace it with
   item 7's seam after merge.
4. **Test quality** — Lane A catches the defect and over-application but not
   `checkAndUpdateFocus` presence/absence (mutations A2, A6 silent) and can move real windows during
   `swift test` (demonstrated: 2 real `setFrame` calls once an unrelated one-line filter change is made).
   Lane B pins step content/order/cardinality, the click flag, the call site and the overlay predicate,
   but never exercises the tick's guards (B2 silent) or the overlay wiring (B9/B10 silent). **B wins on
   coverage density and isolation**, with two specific gaps to close (items 5, 6).
5. **Verdict** — **Ship Lane B as the base.** Backport from A only the *intent* of call-site coverage,
   via a seam. Before merge: items 1 (one enumeration per tick), 2 (failure backoff / non-movable skip),
   3 (AX messaging timeout), 4 (mouse-down suppression), 5–6 (the two missing guard/wiring tests), then
   7 and 8 as follow-ups.

---

## 7. Verification log (so the numbers above are reproducible)

- `swift build` / `swift test` in both worktrees: `Build complete`, `301 tests in 22 suites passed` (A),
  `307 tests in 24 suites passed` (B). Re-run after every experiment; final state of all three worktrees
  is `git status --porcelain` empty.
- Pass-cost benchmarks: temporary `@Suite` files added under `Tests/SpoolKitTests/ZZ*.swift`, run with
  `swift test --filter ...`, then deleted. Warmup 5–20 iterations, 60–300 measured iterations.
- Overlay placement counts: `nonisolated(unsafe) static var zzPlacementCount` counters inserted in
  `FocusBackdropWindow.update` and `SplitHandleOverlay.update` immediately before their `setFrame`, run,
  then reverted with a `Sources/` backup restore + `git status` check.
- Real-window exposure: `Window.zzSetFrameCalls` counter inserted in `Window.setFrame`, plus the
  one-line `isManaged` change described in §4.3; both reverted.
- Mutation runs: source edited, full `swift test`, filtered output for `✘ Test "`, then restore from
  `/tmp/*.bak` or `git checkout` and re-run to confirm green.
- Micro-benchmarks outside the package (`swift /tmp/bench-*.swift`): `CGWindowListCopyWindowInfo`
  `.optionAll` 1.77–1.90 ms / `.optionOnScreenOnly` 0.21–0.23 ms on 167 windows; AX position+size read
  0.078 ms; `setFrame(display: true)` on a borderless 12×400 window 0.24 ms; tracking-area remove+add
  0.0024 ms; `NSVisualEffectView` backdrop `setFrame` + corner radius 0.15 ms.
- Disk hygiene (AGENTS.md §4): `df -h /System/Volumes/Data` before and after — 86 GiB → 85 GiB free, no
  new large files under `/tmp`; all probes were 4 KiB scripts and the temporary test files were deleted.
