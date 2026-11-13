import Testing
import Foundation
import SpoolOS
@testable import SpoolCore

@Suite("FloatingLayer ordering and focus ownership")
struct FloatingLayerTests {

    @Test("adding keeps a bottom-to-top stack, raises duplicates, and removal clears membership")
    func stackMembershipAndOrder() {
        let layer = FloatingLayer()
        #expect(layer.isEmpty)
        #expect(layer.count == 0)
        #expect(layer.mostRecent == nil)
        #expect(layer.entryPoint == nil)

        layer.add(1)
        layer.add(2)
        layer.add(3)
        layer.add(1)
        #expect(layer.order == [2, 3, 1])
        #expect(layer.count == 3)
        #expect(layer.contains(1))
        #expect(!layer.contains(99))

        layer.cache(3, as: .floating, sizeIsSettable: false)
        layer.remove(3)
        #expect(layer.order == [2, 1])
        #expect(layer.recency == [1, 2])
        #expect(!layer.contains(3))
        #expect(layer.cachedClass(3) == nil)
    }

    @Test("pruning drops dead windows from both orders and the classification cache")
    func pruningPreservesLiveOrdering() {
        let layer = FloatingLayer()
        layer.add(1)
        layer.add(2)
        layer.add(3)
        layer.touchRecency(2)
        layer.cache(2, as: .floating, sizeIsSettable: true)
        layer.cache(3, as: .floating, sizeIsSettable: false)

        layer.prune(toLive: [1, 3])

        #expect(layer.order == [1, 3])
        #expect(layer.recency == [3, 1])
        #expect(layer.cachedClass(2) == nil)
        #expect(layer.cachedClass(3) == .floating)
    }

    @Test("recency remains independent from stacking order and selects the entry point")
    func recencySelectsEntryPoint() {
        let layer = FloatingLayer()
        layer.add(1)
        layer.add(2)
        layer.add(3)
        layer.touchRecency(1)

        #expect(layer.order == [1, 2, 3])
        #expect(layer.recency == [1, 3, 2])
        #expect(layer.mostRecent == 1)
        #expect(layer.entryPoint == 1)
    }

    @Test("horizontal navigation walks stack order and wraps at both ends")
    func horizontalNavigationWraps() {
        let layer = FloatingLayer()
        layer.add(1)
        layer.add(2)
        layer.add(3)

        #expect(layer.neighbour(of: 1, direction: .right) == 2)
        #expect(layer.neighbour(of: 2, direction: .right) == 3)
        #expect(layer.neighbour(of: 3, direction: .right) == 1)
        #expect(layer.neighbour(of: 3, direction: .left) == 2)
        #expect(layer.neighbour(of: 2, direction: .left) == 1)
        #expect(layer.neighbour(of: 1, direction: .left) == 3)
    }

    @Test("vertical, empty, and unknown-start navigation have defined results")
    func navigationEdgeCases() {
        let empty = FloatingLayer()
        #expect(empty.neighbour(of: 1, direction: .right) == nil)

        let layer = FloatingLayer()
        layer.add(1)
        layer.add(2)
        #expect(layer.neighbour(of: 1, direction: .up) == nil)
        #expect(layer.neighbour(of: 1, direction: .down) == nil)
        #expect(layer.neighbour(of: 99, direction: .right) == 1)
        #expect(layer.neighbour(of: 99, direction: .left) == 2)
    }

    @Test("a cached classification and size answer survive until invalidated")
    func classificationCacheLifecycle() {
        let layer = FloatingLayer()
        layer.add(1)
        layer.cache(1, as: .floating, sizeIsSettable: true)

        #expect(layer.cachedClass(1) == .floating)
        #expect(layer.cachedSizeIsSettable(1) == true)

        layer.invalidate(1)
        #expect(layer.cachedClass(1) == nil)
        #expect(layer.cachedSizeIsSettable(1) == nil)
    }

    @Test("invalidating a classification also returns membership to the reconciler")
    func invalidationClearsMembershipAndRecency() {
        let layer = FloatingLayer()
        layer.add(1)
        layer.add(2)
        layer.cache(1, as: .floating, sizeIsSettable: true)

        layer.invalidate(1)

        #expect(!layer.contains(1))
        #expect(layer.order == [2])
        #expect(layer.recency == [2])
    }

    @Test("raising is requested bottom-to-top so the stack ends in layer order")
    func raiseSequenceMatchesBottomToTopOrder() {
        let layer = FloatingLayer()
        layer.add(1)
        layer.add(2)
        layer.add(3)

        #expect(layer.raiseSequence == [1, 2, 3])
        #expect(layer.raiseSequence.last == layer.order.last)
    }

    @Test("each focus-owner value exposes only its own layer payload")
    func focusOwnerPayloads() {
        let nodeID = UUID()

        let tiling = FocusOwner.tiling(nodeID)
        #expect(tiling.tilingNodeID == nodeID)
        #expect(tiling.floatingWindowID == nil)
        #expect(!tiling.isFloating)

        let floating = FocusOwner.floating(42)
        #expect(floating.floatingWindowID == 42)
        #expect(floating.tilingNodeID == nil)
        #expect(floating.isFloating)

        #expect(FocusOwner.none.tilingNodeID == nil)
        #expect(FocusOwner.none.floatingWindowID == nil)
        #expect(!FocusOwner.none.isFloating)
    }

    @Test("the focus-owner representation cannot claim two layers at once")
    func focusOwnerLayersAreDistinct() {
        let tiling = FocusOwner.tiling(UUID())
        let floating = FocusOwner.floating(42)

        #expect(tiling != floating)
        #expect(tiling != .none)
        #expect(floating != .none)
        #expect(tiling.isFloating != floating.isFloating)
    }
}
