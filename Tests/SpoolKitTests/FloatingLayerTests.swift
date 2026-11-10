import Testing
import Foundation
import SpoolKit
@testable import SpoolCore

/// Floating layer membership, ordering and navigation.
/// Spec: `.scratch/floating-layer/spec.md` §1, §9.3.
@Suite("Floating layer")
struct FloatingLayerTests {

    @Test("a new layer is empty")
    func empty() {
        let layer = FloatingLayer()
        #expect(layer.isEmpty)
        #expect(layer.count == 0)
        #expect(layer.entryPoint == nil)
        #expect(layer.mostRecent == nil)
    }

    @Test("adding appends to the top of the stack")
    func addAppends() {
        let layer = FloatingLayer()
        layer.add(1)
        layer.add(2)
        layer.add(3)
        #expect(layer.order == [1, 2, 3])
        #expect(layer.count == 3)
        #expect(layer.contains(1))
        #expect(!layer.contains(99))
    }

    @Test("adding an existing window raises it instead of duplicating it")
    func addIsIdempotent() {
        let layer = FloatingLayer()
        layer.add(1)
        layer.add(2)
        layer.add(1)
        #expect(layer.order == [2, 1], "re-adding must not duplicate")
        #expect(layer.count == 2)
    }

    @Test("removing clears both orders and the cache")
    func removeClears() {
        let layer = FloatingLayer()
        layer.add(1)
        layer.add(2)
        layer.cache(1, as: .floating, sizeIsSettable: true)
        layer.remove(1)
        #expect(layer.order == [2])
        #expect(!layer.contains(1))
        #expect(layer.cachedClass(1) == nil)
    }

    @Test("pruning drops windows that no longer exist")
    func prune() {
        let layer = FloatingLayer()
        layer.add(1)
        layer.add(2)
        layer.add(3)
        // Adds leave recency most-recent-first: [3, 2, 1]. Touching 2 makes it
        // [2, 3, 1], so pruning 2 must leave [3, 1] — stack order preserved,
        // recency order preserved.
        layer.touchRecency(2)
        #expect(layer.recency == [2, 3, 1])

        layer.prune(toLive: [1, 3])
        #expect(layer.order == [1, 3], "stack order must survive the prune")
        #expect(layer.recency == [3, 1], "pruned ids leave recency too, keeping the rest in order")
    }

    // MARK: - Recency vs stacking order (§9.1)

    @Test("recency is independent of the stacking order")
    func recencySeparateFromOrder() {
        let layer = FloatingLayer()
        layer.add(1)
        layer.add(2)
        layer.add(3)
        // Stacking: 1,2,3. Now focus 1 without changing the stack.
        layer.touchRecency(1)
        #expect(layer.order == [1, 2, 3], "touching recency must not reorder the stack")
        #expect(layer.recency.first == 1)
        #expect(layer.mostRecent == 1)
        #expect(layer.entryPoint == 1, "focus floating targets the most recently used float")
    }

    @Test("the top of the stack is the fallback entry point")
    func entryPointFallback() {
        let layer = FloatingLayer()
        layer.add(7)
        layer.add(8)
        // Only the topmost float was ever added, so recency is 8 but order top is 8 too.
        #expect(layer.entryPoint == 8)
        // Drop recency entirely to prove the fallback is the stack top.
        layer.prune(toLive: [8])
        #expect(layer.entryPoint == 8)
    }

    // MARK: - Navigation (§9.3)

    @Test("left and right walk the stack in order")
    func walksOrder() {
        let layer = FloatingLayer()
        layer.add(1)
        layer.add(2)
        layer.add(3)
        #expect(layer.neighbour(of: 1, direction: .right) == 2)
        #expect(layer.neighbour(of: 2, direction: .right) == 3)
        #expect(layer.neighbour(of: 3, direction: .left) == 2)
        #expect(layer.neighbour(of: 2, direction: .left) == 1)
    }

    @Test("both ends wrap unconditionally")
    func wrapsUnconditionally() {
        let layer = FloatingLayer()
        layer.add(1)
        layer.add(2)
        layer.add(3)
        // i3 wraps floats at the edge regardless of focus_wrapping.
        #expect(layer.neighbour(of: 3, direction: .right) == 1)
        #expect(layer.neighbour(of: 1, direction: .left) == 3)
    }

    @Test("up and down do nothing on a float")
    func verticalDoesNothing() {
        let layer = FloatingLayer()
        layer.add(1)
        layer.add(2)
        // i3 returns NULL for a non-horizontal direction on a floating container.
        #expect(layer.neighbour(of: 1, direction: .up) == nil)
        #expect(layer.neighbour(of: 1, direction: .down) == nil)
    }

    @Test("a single float wraps to itself")
    func singleFloat() {
        let layer = FloatingLayer()
        layer.add(1)
        #expect(layer.neighbour(of: 1, direction: .right) == 1)
        #expect(layer.neighbour(of: 1, direction: .left) == 1)
    }

    @Test("an empty layer has no neighbour")
    func emptyNeighbour() {
        let layer = FloatingLayer()
        #expect(layer.neighbour(of: 1, direction: .right) == nil)
    }

    @Test("a window not in the layer starts from the far end")
    func unknownCurrentStartsAtEdge() {
        let layer = FloatingLayer()
        layer.add(1)
        layer.add(2)
        #expect(layer.neighbour(of: 99, direction: .right) == 1)
        #expect(layer.neighbour(of: 99, direction: .left) == 2)
    }

    // MARK: - Classification cache (§9.2 细则 2)

    @Test("cached size-settability survives until invalidated")
    func cacheLifecycle() {
        let layer = FloatingLayer()
        layer.add(1)
        layer.cache(1, as: .floating, sizeIsSettable: true)
        #expect(layer.cachedClass(1) == .floating)
        #expect(layer.cachedSizeIsSettable(1) == true)

        layer.invalidate(1)
        #expect(layer.cachedClass(1) == nil)
        #expect(layer.cachedSizeIsSettable(1) == nil)
    }

    @Test("raise sequence is bottom-to-top, which is the order to raise them in")
    func raiseSequence() {
        let layer = FloatingLayer()
        layer.add(1)
        layer.add(2)
        layer.add(3)
        // Each AXRaise puts its target just below the frontmost app's window, so
        // the last one raised ends up highest. Raising bottom-first therefore
        // leaves order.last on top, which is what the layer means by "top".
        #expect(layer.raiseSequence == [1, 2, 3])
        #expect(layer.raiseSequence.last == layer.order.last,
                "the last window raised must be the top of the stack")
    }
}

/// Focus ownership. Spec: `.scratch/floating-layer/spec.md` §7.3.
@Suite("Focus ownership")
struct FocusOwnerTests {

    @Test("a tiling owner reports the node, not a window")
    func tilingOwner() {
        let nodeID = UUID()
        let owner = FocusOwner.tiling(nodeID)
        #expect(owner.tilingNodeID == nodeID)
        #expect(owner.floatingWindowID == nil)
        #expect(!owner.isFloating)
    }

    @Test("a floating owner reports the window, not a node")
    func floatingOwner() {
        let owner = FocusOwner.floating(42)
        #expect(owner.floatingWindowID == 42)
        #expect(owner.tilingNodeID == nil)
        #expect(owner.isFloating)
    }

    @Test("no owner reports neither")
    func noneOwner() {
        let owner = FocusOwner.none
        #expect(owner.tilingNodeID == nil)
        #expect(owner.floatingWindowID == nil)
        #expect(!owner.isFloating)
    }

    @Test("the two layers are distinguishable in one value")
    func layersAreDistinct() {
        // The point of the sum type: there is no state where both layers claim
        // focus, so a reader never has to reconcile two optionals.
        let nodeID = UUID()
        let tiling = FocusOwner.tiling(nodeID)
        let floating = FocusOwner.floating(42)
        #expect(tiling != floating)
        #expect(tiling.isFloating != floating.isFloating)
    }
}
