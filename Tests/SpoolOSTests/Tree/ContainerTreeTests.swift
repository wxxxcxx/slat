import Testing
import Foundation
@testable import SpoolOS
@testable import SpoolCore
import SpoolSettings

/// The public behavior of `ContainerTree`: tree mutation, directional navigation,
/// swapping and orientation changes, expressed as short operation sequences and
/// structural invariants rather than one fixture per tree shape.
@Suite("Container tree contract")
struct ContainerTreeContractTests {
    private let screen = Rect(x: 0, y: 0, width: 1_000, height: 800)

    // MARK: - Construction, insertion and removal

    @Test("dwindle places a continuous window sequence by alternating the longer axis")
    func dwindleSequenceUsesLongerAxis() {
        let tree = ContainerTree(config: LayoutConfig(padding: LayoutPadding(all: 10), gap: 10))

        tree.insertDwindle(windowIDs: [101, 102, 103, 104], in: screen)

        expectWellFormed(tree)
        #expect(tree.focusedWindowID == 101)
        #expect(tree.allWindowIDs == [101, 102, 103, 104])

        let leafA = tree.findLeaf(by: 101)!
        let leafB = tree.findLeaf(by: 102)!
        let leafC = tree.findLeaf(by: 103)!
        let leafD = tree.findLeaf(by: 104)!

        guard case .split(let rootID, .horizontal, let rootChildren, let rootRatios) = tree.root,
              case .split(let rightID, .vertical, let rightChildren, let rightRatios) = rootChildren[1],
              case .split(let innerID, .horizontal, let innerChildren, let innerRatios) = rightChildren[1] else {
            Issue.record("four-window dwindle must leave alternating horizontal/vertical splits")
            return
        }

        #expect(rootChildren.map { $0.id } == [leafA.id, rightID])
        #expect(rightChildren.map { $0.id } == [leafB.id, innerID])
        #expect(innerChildren.map { $0.id } == [leafC.id, leafD.id])
        #expect(rootRatios == [0.5, 0.5])
        #expect(rightRatios == [0.5, 0.5])
        #expect(innerRatios == [0.5, 0.5])

        let layouts = tree.computeLayout(in: screen)
        #expect(layouts[rootID] == Rect(x: 10, y: 10, width: 980, height: 780))
        #expect(layouts[leafA.id] == Rect(x: 10, y: 10, width: 485, height: 780))
        #expect(layouts[leafB.id] == Rect(x: 505, y: 10, width: 485, height: 385))
        #expect(layouts[leafC.id] == Rect(x: 505, y: 405, width: 237.5, height: 385))
        #expect(layouts[leafD.id] == Rect(x: 752.5, y: 405, width: 237.5, height: 385))
    }

    @Test("six-window dwindle stays inside a non-zero-origin display")
    func sixWindowDwindleStaysInsideDisplay() {
        let bounds = Rect(x: -220, y: -1_080, width: 1_920, height: 1_080)
        let tree = ContainerTree(config: LayoutConfig(padding: LayoutPadding(all: 12), gap: 12))
        tree.insertDwindle(windowIDs: [92834, 92832, 92829, 92826, 92823, 51004], in: bounds)
        let layouts = tree.computeLayout(in: bounds)
        for (leaf, _) in tree.allLeaves() {
            let rect = layouts[leaf.id]!
            #expect(rect.minX >= bounds.minX)
            #expect(rect.minY >= bounds.minY)
            #expect(rect.maxX <= bounds.maxX)
            #expect(rect.maxY <= bounds.maxY)
        }
        #expect(tree.allLeaves().count == 6)
    }

    @Test("insertion splits only the focused slot and preserves the enclosing tree")
    func insertionPreservesEnclosingSlot() {
        let tree = ContainerTree(config: LayoutConfig(padding: LayoutPadding(all: 0), gap: 0))
        tree.insertDwindle(windowIDs: [101, 102], in: screen)

        let leafA = tree.findLeaf(by: 101)!
        let leafB = tree.findLeaf(by: 102)!
        guard case .split(let rootID, .horizontal, let originalChildren, let originalRatios) = tree.root else {
            Issue.record("two-window dwindle must start with one horizontal split")
            return
        }
        let originalLayouts = tree.computeLayout(in: screen)

        tree.focusedNodeID = leafB.id
        tree.insert(windowID: 103, orientation: .vertical, in: screen)

        expectWellFormed(tree)
        let leafC = tree.findLeaf(by: 103)!
        guard case .split(let newRootID, .horizontal, let newChildren, let newRatios) = tree.root,
              case .split(_, .vertical, let localChildren, let localRatios) = newChildren[1] else {
            Issue.record("insertion must wrap only the target leaf in a local split")
            return
        }

        #expect(newRootID == rootID)
        #expect(newChildren.map { $0.id } == [leafA.id, newChildren[1].id])
        #expect(newChildren[0].id == originalChildren[0].id)
        #expect(newRatios == originalRatios)
        #expect(localChildren.map { $0.id } == [leafB.id, leafC.id])
        #expect(localRatios == [0.5, 0.5])
        #expect(tree.focusedNodeID == leafC.id)

        let newLayouts = tree.computeLayout(in: screen)
        #expect(newLayouts[leafA.id] == originalLayouts[leafA.id])
        #expect(newLayouts[leafB.id]?.x == originalLayouts[leafB.id]?.x)
        #expect(newLayouts[leafB.id]?.width == originalLayouts[leafB.id]?.width)
        #expect(newLayouts[leafC.id]?.x == originalLayouts[leafB.id]?.x)
        #expect(newLayouts[leafB.id]?.height == 400)
        #expect(newLayouts[leafC.id]?.height == 400)
    }

    @Test("removal rebinds surviving ratios and collapses every singleton split")
    func removalPreservesSurvivingSlotsThenCollapses() {
        let tree = ContainerTree(config: .default)
        let leafA = ContainerNode.leaf(windowID: 101)
        let leafB = ContainerNode.leaf(windowID: 102)
        let leafC = ContainerNode.leaf(windowID: 103)
        let rootID = UUID()
        tree.setRoot(ContainerNode.split(
            id: rootID,
            orientation: .horizontal,
            children: [leafA, leafB, leafC],
            ratios: [0.2, 0.3, 0.5]
        ))
        tree.focusedNodeID = leafB.id

        tree.remove(windowID: 102)

        expectWellFormed(tree)
        guard case .split(let survivingRootID, .horizontal, let survivingChildren, let survivingRatios) = tree.root else {
            Issue.record("removing the middle of three children must keep the root split")
            return
        }
        #expect(survivingRootID == rootID)
        #expect(survivingChildren.map { $0.id } == [leafA.id, leafC.id])
        #expect(approximatelyEqual(survivingRatios, [2.0 / 7.0, 5.0 / 7.0]))
        #expect(tree.focusedNodeID == leafA.id)

        tree.remove(windowID: 103)

        expectWellFormed(tree)
        #expect(tree.root?.id == leafA.id)
        #expect(tree.root?.windowID == 101)
        #expect(tree.focusedNodeID == leafA.id)
        #expect(tree.focusStack.isEmpty)
    }

    // MARK: - Focus navigation

    @Test("focus navigation bubbles across axes and follows the parent-child focus stack")
    func focusNavigationUsesTreeAndFocusStack() {
        let leafA = ContainerNode.leaf(windowID: 1)
        let leafB = ContainerNode.leaf(windowID: 2)
        let leafC = ContainerNode.leaf(windowID: 3)
        let vertical = ContainerNode.split(orientation: .vertical, children: [leafB, leafC])
        let root = ContainerNode.split(orientation: .horizontal, children: [leafA, vertical])
        let tree = ContainerTree(config: LayoutConfig(focusWrapping: .on))
        tree.setRoot(root)

        // Record B as the vertical split's focus-stack head before returning to A.
        tree.focusedNodeID = leafC.id
        tree.focusedNodeID = leafB.id
        tree.focusedNodeID = leafA.id

        #expect(tree.focusDirection(.left) == leafB.id)
        #expect(tree.focusedWindowID == 2)
        #expect(tree.focusDirection(.left) == leafA.id)

        tree.focusedNodeID = leafC.id
        #expect(tree.focusParent() == vertical.id)
        #expect(tree.focusChild() == leafC.id)
        #expect(tree.focusParent() == vertical.id)
        #expect(tree.focusParent() == root.id)
        #expect(tree.focusChild() == leafC.id)
    }

    @Test("focus next and previous follow the parent's orientation")
    func focusNextAndPreviousFollowParentOrientation() {
        let leafA = ContainerNode.leaf(windowID: 1)
        let leafB = ContainerNode.leaf(windowID: 2)
        let leafC = ContainerNode.leaf(windowID: 3)
        let tree = ContainerTree(config: .default)
        tree.setRoot(ContainerNode.split(orientation: .vertical, children: [leafA, leafB, leafC]))
        tree.focusedNodeID = leafA.id

        #expect(tree.focusNext() == leafB.id)
        #expect(tree.focusNext() == leafC.id)
        #expect(tree.focusPrev() == leafB.id)
        #expect(tree.focusPrev() == leafA.id)
    }

    @Test("on, off and force wrapping differ at inner and outer edges")
    func focusWrappingModesDiverge() {
        let outer = ContainerNode.leaf(windowID: 99)
        let leafA = ContainerNode.leaf(windowID: 1)
        let leafB = ContainerNode.leaf(windowID: 2)
        let nested = ContainerNode.split(
            orientation: .horizontal,
            children: [outer, ContainerNode.split(orientation: .horizontal, children: [leafA, leafB])]
        )

        #expect(wrappedTarget(root: nested, focus: leafA, direction: .left, mode: .force) == leafB.id)
        #expect(wrappedTarget(root: nested, focus: leafA, direction: .left, mode: .on) == outer.id)
        #expect(wrappedTarget(root: nested, focus: leafA, direction: .left, mode: .off) == outer.id)

        let flat = ContainerNode.split(orientation: .horizontal, children: [leafA, leafB])
        #expect(wrappedTarget(root: flat, focus: leafA, direction: .left, mode: .off) == leafA.id)
        #expect(wrappedTarget(root: flat, focus: leafA, direction: .left, mode: .on) == leafB.id)
        #expect(wrappedTarget(root: flat, focus: leafA, direction: .left, mode: .force) == leafB.id)
    }

    // MARK: - Directional swap

    @Test("directional swap exchanges windows between fixed ratio slots")
    func directionalSwapKeepsRatiosOnSlots() {
        let leafA = ContainerNode.leaf(windowID: 1)
        let leafB = ContainerNode.leaf(windowID: 2)
        let tree = ContainerTree(config: .default)
        tree.setRoot(ContainerNode.split(
            orientation: .horizontal,
            children: [leafA, leafB],
            ratios: [0.7, 0.3]
        ))
        tree.focusedNodeID = leafA.id
        let before = tree.computeLayout(in: screen)

        let firstSwap = tree.swapDirection(.right)
        #expect(firstSwap?.0 == WindowID(1))
        #expect(firstSwap?.1 == WindowID(2))
        #expect(tree.root?.children.map { $0.id } == [leafB.id, leafA.id])
        #expect(tree.root?.ratios == [0.7, 0.3])
        #expect(tree.focusedNodeID == leafA.id)
        #expect(tree.focusedWindowID == 1)

        let after = tree.computeLayout(in: screen)
        #expect(after[leafA.id] == before[leafB.id])
        #expect(after[leafB.id] == before[leafA.id])

        let secondSwap = tree.swapDirection(.left)
        #expect(secondSwap?.0 == WindowID(1))
        #expect(secondSwap?.1 == WindowID(2))
        #expect(tree.root?.children.map { $0.id } == [leafA.id, leafB.id])
        #expect(tree.root?.ratios == [0.7, 0.3])
    }

    @Test("cross-level directional swap descends the target's focus stack")
    func crossLevelSwapDescendsTargetFocusStack() {
        let leafA = ContainerNode.leaf(windowID: 1)
        let leafB = ContainerNode.leaf(windowID: 2)
        let leafC = ContainerNode.leaf(windowID: 3)
        let verticalID = UUID()
        let vertical = ContainerNode.split(
            id: verticalID,
            orientation: .vertical,
            children: [leafB, leafC],
            ratios: [0.4, 0.6]
        )
        let rootID = UUID()
        let tree = ContainerTree(config: .default)
        tree.setRoot(ContainerNode.split(
            id: rootID,
            orientation: .horizontal,
            children: [leafA, vertical],
            ratios: [0.25, 0.75]
        ))

        tree.focusedNodeID = leafB.id
        tree.focusedNodeID = leafC.id
        tree.focusedNodeID = leafA.id

        let swapped = tree.swapDirection(.right)
        #expect(swapped?.0 == WindowID(1))
        #expect(swapped?.1 == WindowID(3))
        expectWellFormed(tree)
        #expect(tree.root?.id == rootID)
        #expect(tree.root?.ratios == [0.25, 0.75])
        #expect(tree.root?.children.map { $0.id } == [leafC.id, verticalID])

        guard case .split(let movedVerticalID, .vertical, let movedChildren, let movedRatios) = tree.root?.children[1] else {
            Issue.record("the target split identity and orientation must survive the swap")
            return
        }
        #expect(movedVerticalID == verticalID)
        #expect(movedChildren.map { $0.id } == [leafB.id, leafA.id])
        #expect(movedRatios == [0.4, 0.6])
        #expect(tree.focusedNodeID == leafA.id)
    }

    @Test("directional swap honors off and on wrapping at the tree edge")
    func directionalSwapHonorsWrappingModes() {
        let leafA = ContainerNode.leaf(windowID: 1)
        let leafB = ContainerNode.leaf(windowID: 2)
        let root = ContainerNode.split(orientation: .horizontal, children: [leafA, leafB])

        let off = ContainerTree(config: LayoutConfig(focusWrapping: .off))
        off.setRoot(root)
        off.focusedNodeID = leafB.id
        #expect(off.swapDirection(.right) == nil)
        #expect(off.swapDirection(.up) == nil)
        #expect(off.root == root)
        #expect(off.focusedNodeID == leafB.id)

        let on = ContainerTree(config: LayoutConfig(focusWrapping: .on))
        on.setRoot(root)
        on.focusedNodeID = leafB.id
        let wrappedSwap = on.swapDirection(.right)
        #expect(wrappedSwap?.0 == WindowID(2))
        #expect(wrappedSwap?.1 == WindowID(1))
        #expect(on.root?.children.map { $0.id } == [leafB.id, leafA.id])
        #expect(on.focusedNodeID == leafB.id)
    }

    // MARK: - Orientation

    @Test("orientation flip changes the whole ancestor chain without changing structure")
    func orientationFlipPreservesStructureAndFocus() {
        let leafA = ContainerNode.leaf(windowID: 1)
        let leafB = ContainerNode.leaf(windowID: 2)
        let leafC = ContainerNode.leaf(windowID: 3)
        let leafD = ContainerNode.leaf(windowID: 4)
        let innerID = UUID()
        let middleID = UUID()
        let rootID = UUID()
        let inner = ContainerNode.split(
            id: innerID,
            orientation: .horizontal,
            children: [leafC, leafD],
            ratios: [3.0, 2.0]
        )
        let middle = ContainerNode.split(
            id: middleID,
            orientation: .vertical,
            children: [leafB, inner],
            ratios: [2.0, 1.0]
        )
        let tree = ContainerTree(config: .default)
        tree.setRoot(ContainerNode.split(
            id: rootID,
            orientation: .horizontal,
            children: [leafA, middle],
            ratios: [1.0, 3.0]
        ))
        tree.focusedNodeID = leafD.id

        #expect(tree.setOrientation(.vertical))
        expectWellFormed(tree)
        #expect(tree.root?.id == rootID)
        #expect(tree.root?.orientation == .vertical)
        #expect(tree.root?.children.map { $0.id } == [leafA.id, middleID])
        #expect(tree.root?.ratios == [1.0, 3.0])

        guard case .split(let movedMiddleID, .horizontal, let middleChildren, let middleRatios) = tree.root?.children[1],
              case .split(let movedInnerID, .vertical, let innerChildren, let innerRatios) = middleChildren[1] else {
            Issue.record("orientation flip must preserve the split chain")
            return
        }
        #expect(movedMiddleID == middleID)
        #expect(movedInnerID == innerID)
        #expect(middleChildren.map { $0.id } == [leafB.id, innerID])
        #expect(innerChildren.map { $0.id } == [leafC.id, leafD.id])
        #expect(middleRatios == [2.0, 1.0])
        #expect(innerRatios == [3.0, 2.0])
        #expect(tree.focusedNodeID == leafD.id)
        #expect(tree.findNode(by: leafD.id) != nil)
    }

    @Test("orientation no-op leaves the tree identical and a singleton has no target")
    func orientationNoopAndSingletonAreSafe() {
        let leafA = ContainerNode.leaf(windowID: 1)
        let leafB = ContainerNode.leaf(windowID: 2)
        let root = ContainerNode.split(
            orientation: .horizontal,
            children: [leafA, leafB],
            ratios: [0.7, 0.3]
        )
        let tree = ContainerTree(config: .default)
        tree.setRoot(root)
        tree.focusedNodeID = leafA.id

        #expect(tree.setOrientation(.horizontal) == false)
        #expect(tree.root == root)
        #expect(tree.focusedNodeID == leafA.id)

        let singleton = ContainerTree(config: .default)
        singleton.setRoot(leafA)
        singleton.focusedNodeID = leafA.id
        #expect(singleton.setOrientation(.vertical) == false)
        #expect(singleton.root == leafA)
        #expect(singleton.focusedNodeID == leafA.id)
    }

    @Test("orientation from a focused split starts at that split's parent")
    func orientationFromFocusedSplitUsesParent() {
        let leafA = ContainerNode.leaf(windowID: 1)
        let leafB = ContainerNode.leaf(windowID: 2)
        let leafC = ContainerNode.leaf(windowID: 3)
        let vertical = ContainerNode.split(orientation: .vertical, children: [leafB, leafC])
        let root = ContainerNode.split(orientation: .horizontal, children: [leafA, vertical])
        let tree = ContainerTree(config: .default)
        tree.setRoot(root)
        tree.focusedNodeID = vertical.id

        #expect(tree.setOrientation(.horizontal) == false)
        #expect(tree.root == root)
        #expect(tree.setOrientation(.vertical))
        #expect(tree.root?.orientation == .vertical)
        #expect(tree.root?.children[1].orientation == .vertical)
        #expect(tree.focusedNodeID == vertical.id)
    }

    // MARK: - Helpers

    private func wrappedTarget(
        root: ContainerNode,
        focus: ContainerNode,
        direction: Direction,
        mode: FocusWrapping
    ) -> UUID? {
        let tree = ContainerTree(config: LayoutConfig(focusWrapping: mode))
        tree.setRoot(root)
        tree.focusedNodeID = focus.id
        return tree.focusDirection(direction)
    }

    private func expectWellFormed(_ tree: ContainerTree) {
        guard let root = tree.root else {
            #expect(tree.focusedNodeID == nil)
            return
        }

        var nodeIDs = Set<UUID>()
        var windowIDs = Set<WindowID>()

        func visit(_ node: ContainerNode) {
            #expect(nodeIDs.insert(node.id).inserted)
            switch node {
            case .leaf(_, let windowID):
                #expect(windowIDs.insert(windowID).inserted)
            case .split(_, _, let children, let ratios):
                #expect(!children.isEmpty)
                #expect(children.count == ratios.count)
                #expect(ratios.allSatisfy { $0 > 0 })
                children.forEach(visit)
            }
        }

        visit(root)
        if let focusedNodeID = tree.focusedNodeID {
            #expect(nodeIDs.contains(focusedNodeID))
        }
    }

    private func approximatelyEqual(_ lhs: [Double], _ rhs: [Double]) -> Bool {
        lhs.count == rhs.count && zip(lhs, rhs).allSatisfy { abs($0 - $1) < 1e-12 }
    }
}
