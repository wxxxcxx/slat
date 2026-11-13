import Testing
import SpoolOS
@testable import SpoolCore

/// Floating actions as the coordinator exposes them to the user: classification, focus ownership,
/// layer membership, and the commands that must stay still while a geometry settle is in flight.
///
/// The coordinator is built once by `CoordinatorScenario`; each test supplies only the desktop facts and
/// the command or reconciliation pass that should change the observable tree, floating layer, or focus.
@Suite("Coordinator floating actions")
struct FloatingCoordinatorTests {

    @Test("a runtime subrole change reclassifies a window and unchanged facts reuse the cache")
    @MainActor
    func runtimeSubroleChangeReclassifiesThroughCache() {
        let scenario = CoordinatorScenario()
        let id: WindowID = 7_000_001
        let standard = WindowFacts(layer: .normal, isOnScreen: true, subrole: "AXStandardWindow")
        let dialog = WindowFacts(layer: .normal, isOnScreen: true, subrole: "AXDialog")
        var probes = 0

        #expect(scenario.coordinator.classify(id: id, facts: standard, querySizeSettable: {
            probes += 1
            return true
        }) == .tiled)
        #expect(probes == 1)

        #expect(scenario.coordinator.classify(id: id, facts: standard, querySizeSettable: {
            probes += 1
            return true
        }) == .tiled)
        #expect(probes == 1, "unchanged facts must reuse the cached classification")

        #expect(scenario.coordinator.classify(id: id, facts: dialog, querySizeSettable: {
            probes += 1
            return true
        }) == .floating)

        #expect(scenario.coordinator.classify(id: id, facts: standard, querySizeSettable: {
            probes += 1
            return false
        }) == .floating)
        #expect(probes == 2, "a changed subrole must run the size probe again")
    }

    @Test("a transient unreadable subrole keeps tiled membership and can initialize into the tiling layer")
    @MainActor
    func unreadableSubrolePreservesAndInitializesClassification() {
        let scenario = CoordinatorScenario()
        let tiledID: WindowID = 7_000_002
        let initializingID: WindowID = 7_000_003
        let standard = WindowFacts(layer: .normal, isOnScreen: true, subrole: "AXStandardWindow")
        let unreadable = WindowFacts(layer: .normal, isOnScreen: true, subrole: nil)
        var probes = 0

        #expect(scenario.coordinator.classify(id: tiledID, facts: standard, querySizeSettable: {
            probes += 1
            return true
        }) == .tiled)
        #expect(scenario.coordinator.classify(id: tiledID, facts: unreadable, querySizeSettable: {
            probes += 1
            return true
        }) == .tiled)
        #expect(probes == 1, "an AX hiccup must not downgrade or re-probe a settled tiled window")
        #expect(scenario.coordinator.classify(id: tiledID, facts: standard, querySizeSettable: {
            probes += 1
            return true
        }) == .tiled)
        #expect(probes == 1)

        #expect(scenario.coordinator.classify(id: initializingID, facts: unreadable, querySizeSettable: {
            probes += 1
            return true
        }) == .floating)
        #expect(scenario.coordinator.classify(id: initializingID, facts: standard, querySizeSettable: {
            probes += 1
            return true
        }) == .tiled)
        #expect(probes == 3, "initial nil to a concrete subrole must classify again")
    }

    @Test("closing the focused float returns focus to the tiled window")
    @MainActor
    func closingFocusedFloatReturnsFocusToTiling() {
        let tiledID: WindowID = 7_000_010
        let floatID: WindowID = 7_000_011
        let scenario = CoordinatorScenario(
            windows: [
                SharedFixtures.window(tiledID, frame: Rect(x: 0, y: 0, width: 800, height: 600), title: "Tiled"),
                SharedFixtures.window(floatID, frame: Rect(x: 100, y: 100, width: 500, height: 400), title: "Float"),
            ],
            treeWindowIDs: [tiledID]
        )
        scenario.coordinator.floatingLayer.add(floatID)
        scenario.coordinator.focusFloating()
        #expect(scenario.coordinator.focusOwner == .floating(floatID))

        scenario.close(floatID)
        #expect(scenario.reconcile() == .ran)

        #expect(scenario.coordinator.floatingLayer.isEmpty)
        #expect(!scenario.coordinator.isFocusFloating)
        #expect(scenario.coordinator.focusedWindowID == tiledID)
    }

    @Test("focusing an empty floating layer leaves the tiled window focused")
    @MainActor
    func emptyFloatingLayerDoesNotCaptureFocus() {
        let tiledID: WindowID = 7_000_012
        let scenario = CoordinatorScenario(
            windows: [
                SharedFixtures.window(tiledID, frame: Rect(x: 0, y: 0, width: 800, height: 600), title: "Tiled"),
            ],
            treeWindowIDs: [tiledID]
        )
        scenario.coordinator.focusTiling()

        scenario.coordinator.focusFloating()

        #expect(scenario.coordinator.floatingLayer.isEmpty)
        #expect(!scenario.coordinator.isFocusFloating)
        #expect(scenario.coordinator.focusedWindowID == tiledID)
    }

    @Test("closing the focused float with no tiled windows focuses the surviving float")
    @MainActor
    func closingFocusedFloatKeepsFocusInFloatingLayer() {
        let firstFloat: WindowID = 7_000_020
        let secondFloat: WindowID = 7_000_021
        let scenario = CoordinatorScenario(windows: [
            SharedFixtures.window(firstFloat, frame: Rect(x: 40, y: 40, width: 500, height: 400), title: "First"),
            SharedFixtures.window(secondFloat, frame: Rect(x: 120, y: 120, width: 500, height: 400), title: "Second"),
        ])
        scenario.coordinator.floatingLayer.add(firstFloat)
        scenario.coordinator.floatingLayer.add(secondFloat)
        scenario.coordinator.focusFloating()
        #expect(scenario.coordinator.focusOwner == .floating(secondFloat))

        scenario.close(secondFloat)
        #expect(scenario.reconcile() == .ran)

        #expect(scenario.tree.allWindowIDs.isEmpty)
        #expect(scenario.coordinator.floatingLayer.order == [firstFloat])
        #expect(scenario.coordinator.focusOwner == .floating(firstFloat))
        #expect(scenario.coordinator.focusedWindowID == firstFloat)
    }

    @Test("the last tiled window can move to floating and back without losing focus")
    @MainActor
    func lastTiledWindowTogglesBetweenLayers() {
        let id: WindowID = 7_000_030
        let scenario = CoordinatorScenario(
            windows: [
                SharedFixtures.window(id, frame: Rect(x: 0, y: 0, width: 800, height: 600), title: "Only"),
            ],
            treeWindowIDs: [id]
        )
        scenario.coordinator.focusTiling()

        #expect(scenario.coordinator.toggleFloating() == .floating)
        #expect(scenario.tree.allWindowIDs.isEmpty)
        #expect(scenario.coordinator.floatingLayer.order == [id])
        #expect(scenario.coordinator.focusOwner == .floating(id))
        #expect(scenario.coordinator.focusedWindowID == id)

        #expect(scenario.coordinator.toggleFloating() == .tiled)
        #expect(scenario.tree.allWindowIDs == [id])
        #expect(scenario.coordinator.floatingLayer.isEmpty)
        #expect(!scenario.coordinator.isFocusFloating)
        #expect(scenario.coordinator.focusedWindowID == id)
    }

    @Test("floating commands leave focus and membership unchanged while geometry is settling")
    @MainActor
    func floatingCommandsAreGuardedDuringSettle() {
        let tiledID: WindowID = 7_000_040
        let firstFloat: WindowID = 7_000_041
        let focusedFloat: WindowID = 7_000_042
        let scenario = CoordinatorScenario(
            windows: [
                SharedFixtures.window(tiledID, frame: Rect(x: 0, y: 0, width: 800, height: 600), title: "Tiled"),
                SharedFixtures.window(firstFloat, frame: Rect(x: 40, y: 40, width: 500, height: 400), title: "First"),
                SharedFixtures.window(focusedFloat, frame: Rect(x: 100, y: 100, width: 500, height: 400), title: "Focused"),
            ],
            treeWindowIDs: [tiledID]
        )
        scenario.coordinator.floatingLayer.add(firstFloat)
        scenario.coordinator.floatingLayer.add(focusedFloat)
        scenario.coordinator.focusFloating()
        scenario.coordinator.isApplyingFloatingGeometry = true

        for command in [
            scenario.coordinator.focusLeft,
            scenario.coordinator.focusRight,
            scenario.coordinator.focusUp,
            scenario.coordinator.focusDown,
            scenario.coordinator.focusNext,
            scenario.coordinator.focusPrev,
            scenario.coordinator.focusParent,
            scenario.coordinator.focusChild,
            scenario.coordinator.focusTiling,
            scenario.coordinator.focusFloating,
        ] {
            command()
        }

        #expect(scenario.coordinator.moveFloating(.right) == nil)
        #expect(scenario.coordinator.resizeFloating(.right) == nil)
        #expect(scenario.coordinator.toggleFloating() == nil)
        #expect(scenario.coordinator.focusOwner == .floating(focusedFloat))
        #expect(scenario.coordinator.floatingLayer.order == [firstFloat, focusedFloat])
        #expect(scenario.tree.allWindowIDs == [tiledID])

        scenario.coordinator.isApplyingFloatingGeometry = false
        #expect(scenario.coordinator.toggleFloating() == .tiled)
        #expect(scenario.tree.allWindowIDs == [tiledID, focusedFloat])
    }

    @Test("retiling keeps floating windows out of the tiling tree and preserves their order")
    @MainActor
    func retilingKeepsFloatingWindowsOutOfTree() {
        let first: WindowID = 7_000_050
        let floated: WindowID = 7_000_051
        let second: WindowID = 7_000_052
        let scenario = CoordinatorScenario(windows: [
            SharedFixtures.window(first, frame: Rect(x: 0, y: 0, width: 500, height: 400), title: "First"),
            SharedFixtures.window(floated, frame: Rect(x: 80, y: 80, width: 500, height: 400), title: "Float"),
            SharedFixtures.window(second, frame: Rect(x: 160, y: 160, width: 500, height: 400), title: "Second"),
        ])
        scenario.coordinator.floatingLayer.add(floated)

        scenario.coordinator.retileAll()

        #expect(scenario.tree.allWindowIDs == [first, second])
        #expect(scenario.coordinator.floatingLayer.order == [floated])
        #expect(scenario.tree.allWindowIDs.count + scenario.coordinator.floatingLayer.order.count == 3)
    }

    @Test("retiling with every visible window floating leaves the tiling tree empty")
    @MainActor
    func retilingAllFloatingWindowsLeavesTreeEmpty() {
        let first: WindowID = 7_000_060
        let second: WindowID = 7_000_061
        let scenario = CoordinatorScenario(windows: [
            SharedFixtures.window(first, frame: Rect(x: 40, y: 40, width: 500, height: 400), title: "First"),
            SharedFixtures.window(second, frame: Rect(x: 120, y: 120, width: 500, height: 400), title: "Second"),
        ])
        scenario.coordinator.floatingLayer.add(first)
        scenario.coordinator.floatingLayer.add(second)

        scenario.coordinator.retileAll()

        #expect(scenario.tree.allWindowIDs.isEmpty)
        #expect(scenario.coordinator.floatingLayer.order == [first, second])
    }
}
