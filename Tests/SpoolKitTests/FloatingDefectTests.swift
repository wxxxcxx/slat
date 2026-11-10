import Testing
import Foundation
import SpoolKit
@testable import SpoolCore

/// Tests for the D1-D5 defect fixes in the floating layer and coordinator.
///
/// Tracing:
/// - D1: `.scratch/floating-layer/spec.md` §2 细则 2, §9.7.6, 任务书 D1
/// - D2: `.scratch/floating-layer/spec.md` §3, §9.7.3, 任务书 D2
/// - D4: `.scratch/floating-layer/spec.md` §7.3, §9.7.6, 任务书 D4
/// - D5: `.scratch/floating-layer/spec.md` §4, 任务书 D5
@Suite("Floating window defect fixes D1-D5")
struct FloatingDefectTests {

    // MARK: - D1: Subrole change invalidates cache (§9.2 细则 2, §9.7.6, 任务书 D1)

    @Test("D1: runtime subrole change invalidates classification cache")
    @MainActor
    func subroleChangeInvalidatesCache() {
        let coordinator = TilingCoordinator()
        // Use non-existent high ID to guarantee test isolation from live windows (Review Bug 3)
        let id: WindowID = 4_000_100

        // 1. Initial appearance as AXStandardWindow (resizable)
        let factsStd = WindowFacts(layer: .normal, isOnScreen: true, subrole: "AXStandardWindow")
        var probed = false
        let firstClass = coordinator.classify(id: id, facts: factsStd, querySizeSettable: {
            probed = true
            return true
        })
        #expect(firstClass == .tiled)
        #expect(probed == true)
        #expect(coordinator.classCache[id] == .tiled)
        #expect(coordinator.subroleCache[id] == "AXStandardWindow")

        // 2. Unchanged subrole must reuse cache and avoid AX probe (§9.2 细则 2)
        probed = false
        let reusedClass = coordinator.classify(id: id, facts: factsStd, querySizeSettable: {
            probed = true
            return true
        })
        #expect(reusedClass == .tiled)
        #expect(probed == false, "unchanged subrole must not trigger stage two probe")

        // 3. Subrole changes at runtime to AXDialog (e.g. main window converted to panel)
        let factsDialog = WindowFacts(layer: .normal, isOnScreen: true, subrole: "AXDialog")
        let dialogClass = coordinator.classify(id: id, facts: factsDialog, querySizeSettable: {
            probed = true
            return true
        })
        #expect(dialogClass == .floating, "subrole change to AXDialog must reclassify as floating")
        #expect(coordinator.classCache[id] == .floating)
        #expect(coordinator.subroleCache[id] == "AXDialog")

        // 4. Subrole changes from AXDialog back to AXStandardWindow (not resizable)
        probed = false
        let nonResizableClass = coordinator.classify(id: id, facts: factsStd, querySizeSettable: {
            probed = true
            return false
        })
        #expect(probed == true, "subrole change back to AXStandardWindow must re-run stage two probe")
        #expect(nonResizableClass == .floating)
        #expect(coordinator.classCache[id] == .floating)

        // 5. Subrole changes to nil/empty (must resolve to floating per §9.2 细则 1)
        let factsNil = WindowFacts(layer: .normal, isOnScreen: true, subrole: nil)
        let nilSubroleClass = coordinator.classify(id: id, facts: factsNil, querySizeSettable: {
            probed = true
            return true
        })
        #expect(nilSubroleClass == .floating, "subrole change to nil must resolve to floating")
        #expect(coordinator.classCache[id] == .floating)
    }

    /// Traceability: `/tmp/review-d1-d5.md` Section 3 Bug 4 & Section 2 (P2); `.scratch/floating-layer/spec.md` §2 细则 2, §9.7.6.
    /// A transient nil subrole reading (AX hiccup) must NOT be treated as a subrole change:
    /// it must neither invalidate classCache nor downgrade an already-tiled window to .floating.
    @Test("R4 (Bug 4, P2): AX hiccup (nil subrole) does not downgrade cached tiled classification")
    @MainActor
    func axHiccupDoesNotDowngradeTiledClassification() {
        let coordinator = TilingCoordinator()
        let id: WindowID = 4_000_101

        // 1. Initial classification as AXStandardWindow -> tiled (probed = 1)
        let factsStd = WindowFacts(layer: .normal, isOnScreen: true, subrole: "AXStandardWindow")
        var probeCount = 0
        let firstClass = coordinator.classify(id: id, facts: factsStd, querySizeSettable: {
            probeCount += 1
            return true
        })
        #expect(firstClass == .tiled)
        #expect(probeCount == 1)
        #expect(coordinator.classCache[id] == .tiled)
        #expect(coordinator.subroleCache[id] == "AXStandardWindow")

        // 2. Transient AX hiccup: subrole momentarily reads nil (Review P2)
        // Must NOT invalidate cache, must NOT re-probe, must retain .tiled classification
        let factsHiccup = WindowFacts(layer: .normal, isOnScreen: true, subrole: nil)
        let hiccupClass = coordinator.classify(id: id, facts: factsHiccup, querySizeSettable: {
            probeCount += 1
            return true
        })
        #expect(hiccupClass == .tiled, "AX hiccup must not downgrade tiled window to floating")
        #expect(probeCount == 1, "AX hiccup must not trigger stage two probe")
        #expect(coordinator.classCache[id] == .tiled, "cached class must remain .tiled")
        #expect(coordinator.subroleCache[id] == "AXStandardWindow", "confirmed subrole must not be overwritten by nil hiccup")

        // 3. AX recovers on subsequent tick: subrole reads AXStandardWindow again
        let recoveredClass = coordinator.classify(id: id, facts: factsStd, querySizeSettable: {
            probeCount += 1
            return true
        })
        #expect(recoveredClass == .tiled)
        #expect(probeCount == 1, "recovery must not require extra stage two probes")
        #expect(coordinator.classCache[id] == .tiled)

        // 4. Initial launch transition: nil subrole -> non-nil subrole (Review P1)
        let uninitID: WindowID = 4_000_102
        let initialNilFacts = WindowFacts(layer: .normal, isOnScreen: true, subrole: nil)
        var uninitProbes = 0
        let uninitClass = coordinator.classify(id: uninitID, facts: initialNilFacts, querySizeSettable: {
            uninitProbes += 1
            return true
        })
        #expect(uninitClass == .floating, "initial uninitialized subrole resolves to floating")
        #expect(uninitProbes == 1)
        #expect(coordinator.classCache[uninitID] == .floating)

        // When window finishes initializing and reports AXStandardWindow, cache invalidates and upgrades to tiled
        let initializedFacts = WindowFacts(layer: .normal, isOnScreen: true, subrole: "AXStandardWindow")
        let initClass = coordinator.classify(id: uninitID, facts: initializedFacts, querySizeSettable: {
            uninitProbes += 1
            return true
        })
        #expect(initClass == .tiled, "transition from initial nil to AXStandardWindow must reclassify as tiled")
        #expect(uninitProbes == 2, "transition from nil to non-nil triggers stage two probe")
        #expect(coordinator.classCache[uninitID] == .tiled)
        #expect(coordinator.subroleCache[uninitID] == "AXStandardWindow")
    }

    // MARK: - D2: Floating focus fallback when layer becomes empty (§9.3, §9.7.3, 任务书 D2)

    @Test("D2: forget focused float falls back to tiling focus")
    @MainActor
    func forgetFocusedFloatFallsBack() {
        let coordinator = TilingCoordinator()
        let tiledID: WindowID = 4_000_010
        let floatID: WindowID = 4_000_020

        coordinator.tree.insert(windowID: tiledID, in: Rect(x: 0, y: 0, width: 800, height: 600))
        coordinator.focusTiling()
        #expect(coordinator.focusedWindowID == tiledID)

        coordinator.floatingLayer.add(floatID)
        coordinator.focusFloating()
        #expect(coordinator.focusOwner == .floating(floatID))
        #expect(coordinator.focusedWindowID == floatID)

        // Dropping the focused float via forget must fall back to the tiling tree
        coordinator.forget(floatID)
        #expect(coordinator.floatingLayer.isEmpty)
        #expect(!coordinator.isFocusFloating)
        #expect(coordinator.focusedWindowID == tiledID, "focus must fall back to the surviving tiled window")
    }

    @Test("D2: focusFloating on an empty layer does not get trapped")
    @MainActor
    func focusFloatingEmptyLayerDoesNotTrap() {
        let coordinator = TilingCoordinator()
        let tiledID: WindowID = 4_000_015

        coordinator.tree.insert(windowID: tiledID, in: Rect(x: 0, y: 0, width: 800, height: 600))
        coordinator.focusTiling()

        // Layer is empty, entryPoint is nil
        #expect(coordinator.floatingLayer.isEmpty)
        coordinator.focusFloating()
        #expect(!coordinator.isFocusFloating)
        #expect(coordinator.focusedWindowID == tiledID)
    }

    /// Traceability: `/tmp/review-d1-d5.md` Section 3 Bug 1 & Section 1 (P4/P5/P6); `.scratch/floating-layer/spec.md` §3.
    /// When tiling tree is empty and floating layer has multiple windows, closing the focused float
    /// must preserve floating focus on the surviving float rather than dropping to .none.
    @Test("R1 (Bug 1): forget focused float falls back to surviving float when tree is empty")
    @MainActor
    func forgetFocusedFloatFallsBackToSurvivingFloatWhenTreeEmpty() {
        let coordinator = TilingCoordinator()
        let float1: WindowID = 4_000_201
        let float2: WindowID = 4_000_202

        // Tiling tree is empty
        #expect(coordinator.tree.allWindowIDs.isEmpty)

        coordinator.floatingLayer.add(float1)
        coordinator.floatingLayer.add(float2)
        coordinator.focusFloating()
        #expect(coordinator.focusOwner == .floating(float2))
        #expect(coordinator.focusedWindowID == float2)

        // Dropping the currently focused float2 must fall back to surviving float1
        coordinator.forget(float2)
        #expect(!coordinator.floatingLayer.isEmpty)
        #expect(coordinator.floatingLayer.order == [float1])
        #expect(coordinator.focusOwner == .floating(float1), "focusOwner must be .floating(float1), not .none")
        #expect(coordinator.focusedWindowID == float1)
        #expect(coordinator.isFocusFloating == true)

        // Directional navigation must remain valid (not no-op / dead state)
        coordinator.focusRight()
        #expect(coordinator.focusOwner == .floating(float1), "directional navigation must remain active on surviving float")
        coordinator.focusLeft()
        #expect(coordinator.focusOwner == .floating(float1), "directional navigation must remain active on surviving float")
    }

    // MARK: - D4: toggleFloating removing the last leaf (§9.7.3, §9.7.6, 任务书 D4)

    @Test("D4: toggleFloating single leaf leaves coherent focus state")
    @MainActor
    func toggleFloatingSingleLeaf() {
        let coordinator = TilingCoordinator()
        let winID: WindowID = 4_000_055

        coordinator.tree.insert(windowID: winID, in: Rect(x: 0, y: 0, width: 800, height: 600))
        coordinator.focusTiling()
        #expect(coordinator.tree.allWindowIDs == [winID])
        #expect(coordinator.focusedWindowID == winID)
        #expect(!coordinator.isFocusFloating)

        // 1. Tiling -> floating (removes the ONLY leaf in tree)
        let outcome = coordinator.toggleFloating()
        #expect(outcome == .floating)
        #expect(coordinator.tree.allWindowIDs.isEmpty, "tree must be empty after removing the only leaf")
        #expect(coordinator.tree.focusedNodeID == nil)
        #expect(coordinator.focusOwner == .floating(winID), "focusOwner must unambiguously be .floating(winID)")
        #expect(coordinator.focusedWindowID == winID)
        #expect(coordinator.isFocusFloating == true)
        #expect(coordinator.floatingLayer.order == [winID])

        // 2. Floating -> tiling (restores the window back into empty tree)
        let backOutcome = coordinator.toggleFloating()
        #expect(backOutcome == .tiled)
        #expect(coordinator.tree.allWindowIDs == [winID])
        #expect(coordinator.tree.focusedNodeID != nil)
        #expect(coordinator.focusOwner == .tiling(coordinator.tree.focusedNodeID!))
        #expect(coordinator.focusedWindowID == winID)
        #expect(coordinator.isFocusFloating == false)
        #expect(coordinator.floatingLayer.isEmpty)
    }

    // MARK: - D5: Re-entrancy guards during isApplyingFloatingGeometry (§9.4, 任务书 D5)

    @Test("D5: geometry command re-entrancy is rejected during active settle")
    @MainActor
    func geometryReentrancyGuarded() {
        let coordinator = TilingCoordinator()
        let floatID: WindowID = 4_000_070
        coordinator.floatingLayer.add(floatID)
        coordinator.focusFloating()
        #expect(coordinator.focusOwner == .floating(floatID))

        #expect(!coordinator.isApplyingFloatingGeometry)
        #expect(!coordinator.pendingFocusCheck)

        // Simulate active settle run loop by setting isApplyingFloatingGeometry = true
        coordinator.isApplyingFloatingGeometry = true

        // 1. Re-entrant geometry commands must be rejected immediately (return nil)
        let moveResult = coordinator.moveFloating(.right)
        #expect(moveResult == nil, "moveFloating must be rejected while already applying geometry")

        let resizeResult = coordinator.resizeFloating(.right)
        #expect(resizeResult == nil, "resizeFloating must be rejected while already applying geometry")

        // 2. Incoming focus check during settle must be suppressed and marked pending
        coordinator.checkAndUpdateFocus()
        #expect(coordinator.pendingFocusCheck == true, "focus check must be recorded as pending")
        #expect(coordinator.focusOwner == .floating(floatID), "focusOwner must not change during active settle")

        // 3. Resetting isApplyingFloatingGeometry allows normal operations
        coordinator.isApplyingFloatingGeometry = false
    }

    /// Traceability: `/tmp/review-d1-d5.md` Section 3 Bug 2 (P7), Bug 7, Bug 8; `.scratch/floating-layer/spec.md` §4.
    /// During isApplyingFloatingGeometry (settle window), all entry points that could alter focusOwner
    /// or mutate tree/floatingLayer membership must reject re-entrancy without side effects.
    @Test("R2 (Bug 2, P7): all focus and layer mutating entry points are guarded against re-entrancy during active settle")
    @MainActor
    func reentrancyGuardedAcrossAllFocusAndMutationEntries() {
        let coordinator = TilingCoordinator()
        let tiledID: WindowID = 4_000_601
        let float1: WindowID = 4_000_602
        let float2: WindowID = 4_000_603

        coordinator.tree.insert(windowID: tiledID, in: Rect(x: 0, y: 0, width: 800, height: 600))
        coordinator.floatingLayer.add(float1)
        coordinator.floatingLayer.add(float2)
        coordinator.focusFloating() // Focuses float2
        #expect(coordinator.focusOwner == .floating(float2))

        // Enter active settle window
        coordinator.isApplyingFloatingGeometry = true

        // 1. Directional focus (focusRight / focusLeft / focusUp / focusDown) must NOT change focusOwner (Review P7)
        coordinator.focusRight()
        #expect(coordinator.focusOwner == .floating(float2), "focusRight must not change focusOwner during settle")
        coordinator.focusLeft()
        #expect(coordinator.focusOwner == .floating(float2), "focusLeft must not change focusOwner during settle")
        coordinator.focusUp()
        #expect(coordinator.focusOwner == .floating(float2), "focusUp must not change focusOwner during settle")
        coordinator.focusDown()
        #expect(coordinator.focusOwner == .floating(float2), "focusDown must not change focusOwner during settle")

        // 2. focusNext / focusPrev must be guarded
        coordinator.focusNext()
        #expect(coordinator.focusOwner == .floating(float2), "focusNext must not change focusOwner during settle")
        coordinator.focusPrev()
        #expect(coordinator.focusOwner == .floating(float2), "focusPrev must not change focusOwner during settle")

        // 3. focusParent / focusChild must be guarded
        coordinator.focusParent()
        #expect(coordinator.focusOwner == .floating(float2), "focusParent must not change focusOwner during settle")
        coordinator.focusChild()
        #expect(coordinator.focusOwner == .floating(float2), "focusChild must not change focusOwner during settle")

        // 4. focusFloating / focusTiling must be guarded
        coordinator.focusTiling()
        #expect(coordinator.focusOwner == .floating(float2), "focusTiling must not change focusOwner during settle")
        coordinator.focusFloating()
        #expect(coordinator.focusOwner == .floating(float2), "focusFloating must not change focusOwner during settle")

        // 5. toggleFloating must be rejected immediately (returns nil) and not mutate tree/floatingLayer (Review P7)
        let toggleOutcome = coordinator.toggleFloating()
        #expect(toggleOutcome == nil, "toggleFloating must return nil during active settle")
        #expect(coordinator.focusOwner == .floating(float2), "focusOwner must remain unchanged after blocked toggleFloating")
        #expect(coordinator.floatingLayer.order == [float1, float2], "floatingLayer must not be modified during active settle")
        #expect(coordinator.tree.allWindowIDs == [tiledID], "tree must not be modified during active settle")

        // 6. Bug 8: checkAndUpdateFocus with fromClick: true must preserve fromClick when deferred
        coordinator.checkAndUpdateFocus(fromClick: true)
        #expect(coordinator.pendingFocusCheck == true)
        #expect(coordinator.pendingFocusCheckFromClick == true, "fromClick semantics must be preserved when deferred")

        coordinator.isApplyingFloatingGeometry = false
    }

    // MARK: - Real-machine D2: a retile must not put floats back in the tiling tree (§9.1, §9.7.1)

    /// Traceability: `/tmp/report-realcheck.md` D2; `.scratch/floating-layer/spec.md` §1, §9.7.1;
    /// `Sources/SpoolCore/Runtime/WindowModel.swift` — `tilingCandidates`, `retile`, `adoptSpace`.
    ///
    /// The defect: `retile()` rebuilt the tree from `visibleWindows()` alone, so a window already in the
    /// floating layer was inserted again as a tiled leaf. Two real windows then reported three managed
    /// windows and the float stopped behaving like a float.
    ///
    /// `retile()` itself cannot be called here — it reads `SpoolKit.visibleWindows()` — so the tests
    /// below cover the decision it now makes, and prove the decision is what keeps the tree correct by
    /// feeding the result to `ContainerTree.insertDwindle`, exactly as `retile()` does.
    @Test("D2: tilingCandidates drops the floating windows and keeps Z-order of the rest")
    func tilingCandidatesDropsFloats() {
        let visible: [WindowID] = [4_200_101, 4_200_102, 4_200_103, 4_200_104]
        let floating: [WindowID] = [4_200_102, 4_200_104]

        let candidates = WindowModel.tilingCandidates(visible: visible, floating: floating)
        #expect(candidates == [4_200_101, 4_200_103], "floats leave, the rest keep their order")
    }

    @Test("D2: an empty floating layer keeps every candidate")
    func tilingCandidatesWithEmptyLayer() {
        let visible: [WindowID] = [4_200_111, 4_200_112, 4_200_113]

        #expect(WindowModel.tilingCandidates(visible: visible, floating: []) == visible)
    }

    @Test("D2: floats that are not visible change nothing")
    func tilingCandidatesIgnoresAbsentFloats() {
        let visible: [WindowID] = [4_200_121, 4_200_122]
        let floating: [WindowID] = [4_200_201, 4_200_202]

        #expect(WindowModel.tilingCandidates(visible: visible, floating: floating) == visible)
    }

    @Test("D2: when every visible window is floating the candidate list is empty")
    func tilingCandidatesWhenAllVisibleAreFloating() {
        let visible: [WindowID] = [4_200_131, 4_200_132]

        let candidates = WindowModel.tilingCandidates(visible: visible, floating: visible)
        #expect(candidates.isEmpty)
    }

    /// The reproduction, reduced to data: two real windows, one of them floating. The tree built from
    /// the candidates must hold exactly one leaf, and `status`'s two counts must add up to the two real
    /// windows. Deleting the filter in `tilingCandidates` turns this test red: the tree would hold two
    /// leaves and `tiled + floating` would report three managed windows for two real windows.
    @Test("D2: one float plus one tiled window yields one tiled leaf, and the counts add up")
    func tilingCandidateTreeHasNoDuplicateOfAFloat() {
        let tiled: WindowID = 4_200_141
        let floated: WindowID = 4_200_142
        let visible: [WindowID] = [tiled, floated]
        let floating: [WindowID] = [floated]

        let tree = ContainerTree(config: .default)
        tree.insertDwindle(
            windowIDs: WindowModel.tilingCandidates(visible: visible, floating: floating),
            in: Rect(x: 0, y: 0, width: 1440, height: 900)
        )

        #expect(tree.allWindowIDs == [tiled], "the float must not be a tiled leaf")
        #expect(tree.allLeaves().count == 1)
        #expect(tree.allWindowIDs.count + floating.count == visible.count,
                "tiledWindows + floatingWindows must equal the real window count, not exceed it")
    }

    /// Requirement 4 of the task: filtering must not degrade the Z-order dwindle. With one float among
    /// four visible windows, the three survivors still split in the order they arrived in.
    @Test("D2: the surviving candidates still dwindle in active Z-order")
    func tilingCandidatesKeepDwindleOrder() {
        let first: WindowID = 4_200_151
        let floated: WindowID = 4_200_152
        let second: WindowID = 4_200_153
        let third: WindowID = 4_200_154
        let visible: [WindowID] = [first, floated, second, third]

        let tree = ContainerTree(config: .default)
        tree.insertDwindle(
            windowIDs: WindowModel.tilingCandidates(visible: visible, floating: [floated]),
            in: Rect(x: 0, y: 0, width: 1440, height: 900)
        )

        #expect(tree.allLeaves().map { $0.windowID } == [first, second, third],
                "the leaves must keep the surviving Z-order")
        #expect(tree.focusedWindowID == first, "insertDwindle still focuses the first (most active) window")
    }
}
