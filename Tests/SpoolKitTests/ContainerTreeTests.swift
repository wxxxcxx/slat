import Testing
import Foundation
@testable import SpoolKit
@testable import SpoolCore

@Suite("Container Tree & i3 Layout Tests")
struct ContainerTreeTests {

    @Test("Single window dwindle occupies entire padded screen area")
    func testSingleWindowDwindle() {
        let tree = ContainerTree(config: LayoutConfig(padding: LayoutPadding(all: 10), gap: 10))
        let screen = Rect(x: 0, y: 0, width: 1000, height: 800)

        tree.insertDwindle(windowIDs: [101], in: screen)

        let layouts = tree.computeLayout(in: screen)
        #expect(layouts.count == 1)

        let singleRect = layouts.values.first!
        #expect(singleRect.x == 10)
        #expect(singleRect.y == 10)
        #expect(singleRect.width == 980)
        #expect(singleRect.height == 780)
        #expect(tree.focusedWindowID == 101)
    }

    @Test("Two window dwindle splits horizontally when W >= H")
    func testTwoWindowDwindle() {
        let tree = ContainerTree(config: LayoutConfig(padding: LayoutPadding(all: 0), gap: 10))
        let screen = Rect(x: 0, y: 0, width: 1000, height: 600)

        tree.insertDwindle(windowIDs: [101, 102], in: screen)

        let layouts = tree.computeLayout(in: screen)
        let leaves = tree.allLeaves()
        #expect(leaves.count == 2)

        let rect1 = layouts[leaves.first(where: { $0.windowID == 101 })!.node.id]!
        let rect2 = layouts[leaves.first(where: { $0.windowID == 102 })!.node.id]!

        // Total width = 1000 - 10 (gap) = 990. Each gets 495.
        #expect(rect1.width == 495)
        #expect(rect2.width == 495)
        #expect(rect1.height == 600)
        #expect(rect2.height == 600)
        #expect(rect1.x == 0)
        #expect(rect2.x == 505) // 495 + 10 gap
    }

    @Test("Three window dwindle splits W2 container vertically")
    func testThreeWindowDwindle() {
        let tree = ContainerTree(config: LayoutConfig(padding: LayoutPadding(all: 0), gap: 10))
        let screen = Rect(x: 0, y: 0, width: 1000, height: 800)

        tree.insertDwindle(windowIDs: [101, 102, 103], in: screen)

        let leaves = tree.allLeaves()
        #expect(leaves.count == 3)

        let layouts = tree.computeLayout(in: screen)
        let rect1 = layouts[leaves.first(where: { $0.windowID == 101 })!.node.id]!
        let rect2 = layouts[leaves.first(where: { $0.windowID == 102 })!.node.id]!
        let rect3 = layouts[leaves.first(where: { $0.windowID == 103 })!.node.id]!

        // Left half is W1: width = (1000 - 10) * 0.5 = 495, height = 800
        #expect(rect1.width == 495)
        #expect(rect1.height == 800)

        // Right half (width 495, height 800) is taller than wide (800 > 495), so it auto-splits vertically
        // Total height = 800 - 10 = 790. Each gets 395.
        #expect(rect2.width == 495)
        #expect(rect2.height == 395)
        #expect(rect3.width == 495)
        #expect(rect3.height == 395)
    }

    @Test("Hierarchical focus parent and child navigation")
    func testHierarchicalFocus() {
        let tree = ContainerTree(config: .default)
        let screen = Rect(x: 0, y: 0, width: 1000, height: 800)
        tree.insertDwindle(windowIDs: [101, 102], in: screen)

        let leaf1ID = tree.findLeaf(by: 101)!.id
        #expect(tree.focusedNodeID == leaf1ID)

        // Focus parent
        let parentID = tree.focusParent()
        #expect(parentID != nil)
        #expect(parentID != leaf1ID)
        #expect(tree.focusedNode?.isSplit == true)

        // Focus child
        let childID = tree.focusChild()
        #expect(childID == leaf1ID)
    }

    @Test("Directional navigation among leaf containers")
    func testDirectionalNavigation() {
        let tree = ContainerTree(config: .default)
        let screen = Rect(x: 0, y: 0, width: 1000, height: 800)
        tree.insertDwindle(windowIDs: [101, 102], in: screen)

        let leaf1ID = tree.findLeaf(by: 101)!.id
        let leaf2ID = tree.findLeaf(by: 102)!.id

        tree.focusedNodeID = leaf1ID
        let nextRight = tree.focusDirection(.right)
        #expect(nextRight == leaf2ID)

        let nextLeft = tree.focusDirection(.left)
        #expect(nextLeft == leaf1ID)
    }

    // MARK: - i3 Tree Walking & Focus Wrapping Test Cases (308-focus_wrapping.t)

    @Test("Rule 1: Sibling walk inside horizontal and vertical splits")
    func testSiblingWalkInSplits() {
        // Horizontal split
        let treeH = ContainerTree(config: .default)
        let leafA = ContainerNode.leaf(windowID: 1)
        let leafB = ContainerNode.leaf(windowID: 2)
        treeH.setRoot(ContainerNode.split(orientation: .horizontal, children: [leafA, leafB]))

        treeH.focusedNodeID = leafA.id
        #expect(treeH.focusDirection(.right) == leafB.id)
        #expect(treeH.focusDirection(.left) == leafA.id)
        // Vertical directions in horizontal split with no vertical parents wrap or stay according to mode
        #expect(treeH.focusDirection(.up) == leafA.id)
        #expect(treeH.focusDirection(.down) == leafA.id)

        // Vertical split
        let treeV = ContainerTree(config: .default)
        let leafC = ContainerNode.leaf(windowID: 3)
        let leafD = ContainerNode.leaf(windowID: 4)
        treeV.setRoot(ContainerNode.split(orientation: .vertical, children: [leafC, leafD]))

        treeV.focusedNodeID = leafC.id
        #expect(treeV.focusDirection(.down) == leafD.id)
        #expect(treeV.focusDirection(.up) == leafC.id)
        // Horizontal directions in vertical split with no horizontal parents stay
        #expect(treeV.focusDirection(.left) == leafC.id)
        #expect(treeV.focusDirection(.right) == leafC.id)
    }

    @Test("Rule 2: Axis mismatch does not stop search and bubbles up (hsplit[ A, vsplit[ B, C ] ])")
    func testAxisMismatchBubblesUp() {
        let tree = ContainerTree(config: .default)
        let leafA = ContainerNode.leaf(windowID: 1)
        let leafB = ContainerNode.leaf(windowID: 2)
        let leafC = ContainerNode.leaf(windowID: 3)
        let vsplit = ContainerNode.split(orientation: .vertical, children: [leafB, leafC])
        let root = ContainerNode.split(orientation: .horizontal, children: [leafA, vsplit])
        tree.setRoot(root)

        // Focus C inside vertical split, press left (horizontal) -> bubbles out to A
        tree.focusedNodeID = leafC.id
        let targetID = tree.focusDirection(.left)
        #expect(targetID == leafA.id)
        #expect(tree.focusedWindowID == 1)
    }

    @Test("Rule 3: 'on' mode at outer edge wraps to focus-stack top (not array order)")
    func testFocusWrappingOnWithFocusStackTop() {
        let leafA = ContainerNode.leaf(windowID: 1)
        let leafB = ContainerNode.leaf(windowID: 2)
        let leafC = ContainerNode.leaf(windowID: 3)
        let vsplit = ContainerNode.split(orientation: .vertical, children: [leafB, leafC])
        let root = ContainerNode.split(orientation: .horizontal, children: [leafA, vsplit])

        // Sub-test 3a: Make C the focus-stack top of vsplit
        let tree1 = ContainerTree(config: LayoutConfig(focusWrapping: .on))
        tree1.setRoot(root)
        tree1.focusedNodeID = leafB.id
        tree1.focusedNodeID = leafC.id // C is now most recently focused in vsplit
        tree1.focusedNodeID = leafA.id // Move focus to A

        // Focus left from A wraps around to vsplit's focus-stack top: leafC
        let target1 = tree1.focusDirection(.left)
        #expect(target1 == leafC.id)
        #expect(tree1.focusedWindowID == 3)

        // Sub-test 3b: Make B the focus-stack top of vsplit
        let tree2 = ContainerTree(config: LayoutConfig(focusWrapping: .on))
        tree2.setRoot(root)
        tree2.focusedNodeID = leafC.id
        tree2.focusedNodeID = leafB.id // B is now most recently focused in vsplit
        tree2.focusedNodeID = leafA.id // Move focus to A

        // Focus left from A wraps around to vsplit's focus-stack top: leafB (NOT leafC, even though C is array.last)
        let target2 = tree2.focusDirection(.left)
        #expect(target2 == leafB.id)
        #expect(tree2.focusedWindowID == 2)
    }

    @Test("Rule 4: 'off' mode does not wrap at boundary")
    func testFocusWrappingOff() {
        let tree = ContainerTree(config: LayoutConfig(focusWrapping: .off))
        let leafA = ContainerNode.leaf(windowID: 1)
        let leafB = ContainerNode.leaf(windowID: 2)
        let leafC = ContainerNode.leaf(windowID: 3)
        let vsplit = ContainerNode.split(orientation: .vertical, children: [leafB, leafC])
        let root = ContainerNode.split(orientation: .horizontal, children: [leafA, vsplit])
        tree.setRoot(root)

        // Focus A, press left -> no sibling, off mode ignores wrap, focus stays on A
        tree.focusedNodeID = leafA.id
        let target = tree.focusDirection(.left)
        #expect(target == leafA.id)
        #expect(tree.focusedWindowID == 1)
    }

    @Test("Rule 5: 'force' vs 'on' divergence in hsplit[ X, hsplit[ A, B ] ]")
    func testForceVsOnDivergence() {
        let leafX = ContainerNode.leaf(windowID: 99)
        let leafA = ContainerNode.leaf(windowID: 1)
        let leafB = ContainerNode.leaf(windowID: 2)
        let innerH = ContainerNode.split(orientation: .horizontal, children: [leafA, leafB])
        let root = ContainerNode.split(orientation: .horizontal, children: [leafX, innerH])

        // In 'force' mode: focus A, press left -> wraps within inner split to B (never leaves parent)
        let treeForce = ContainerTree(config: LayoutConfig(focusWrapping: .force))
        treeForce.setRoot(root)
        treeForce.focusedNodeID = leafA.id
        let targetForce = treeForce.focusDirection(.left)
        #expect(targetForce == leafB.id)
        #expect(treeForce.focusedWindowID == 2)

        // In 'on' mode: focus A, press left -> climbs to outer split and finds X
        let treeOn = ContainerTree(config: LayoutConfig(focusWrapping: .on))
        treeOn.setRoot(root)
        treeOn.focusedNodeID = leafA.id
        let targetOn = treeOn.focusDirection(.left)
        #expect(targetOn == leafX.id)
        #expect(treeOn.focusedWindowID == 99)
    }

    @Test("Rule 6: focusParent twice then direction press moves at top level")
    func testFocusParentTwiceThenDirectional() {
        let leafA = ContainerNode.leaf(windowID: 1)
        let leafB = ContainerNode.leaf(windowID: 2)
        let leafC = ContainerNode.leaf(windowID: 3)
        let leafD = ContainerNode.leaf(windowID: 4)
        let leafE = ContainerNode.leaf(windowID: 5)

        let subLeft = ContainerNode.split(orientation: .horizontal, children: [leafA, leafB])
        let leftBranch = ContainerNode.split(orientation: .vertical, children: [subLeft, leafC])
        let rightBranch = ContainerNode.split(orientation: .vertical, children: [leafD, leafE])
        let root = ContainerNode.split(orientation: .horizontal, children: [leftBranch, rightBranch])

        let tree = ContainerTree(config: LayoutConfig(focusWrapping: .force))
        tree.setRoot(root)

        // Start on leafA
        tree.focusedNodeID = leafA.id

        // focusParent 1: focus becomes subLeft
        let p1 = tree.focusParent()
        #expect(p1 == subLeft.id)

        // focusParent 2: focus becomes leftBranch
        let p2 = tree.focusParent()
        #expect(p2 == leftBranch.id)

        // Direction right from leftBranch moves at the top level to rightBranch's leaf
        let target = tree.focusDirection(.right)
        #expect(target == leafD.id || target == leafE.id)
        #expect(tree.focusedNode?.isLeaf == true)
    }

    @Test("Rule 7: focusChild returns the focus-stack top leaf")
    func testFocusChildReturnsFocusStackTop() {
        let tree = ContainerTree(config: .default)
        let leafA = ContainerNode.leaf(windowID: 1)
        let leafB = ContainerNode.leaf(windowID: 2)
        let vsplit = ContainerNode.split(orientation: .vertical, children: [leafA, leafB])
        tree.setRoot(vsplit)

        // Focus B first, so B is on top of vsplit's focus stack
        tree.focusedNodeID = leafB.id

        // Ascend to parent vsplit
        let p = tree.focusParent()
        #expect(p == vsplit.id)
        #expect(tree.focusedNode?.isSplit == true)

        // Descend to child: MUST return B (not A)
        let child = tree.focusChild()
        #expect(child == leafB.id)
        #expect(tree.focusedWindowID == 2)
    }

    @Test("Rule 8: Focused split container as starting point is treated as child of parent")
    func testFocusedSplitContainerStartingPoint() {
        let tree = ContainerTree(config: .default)
        let leafA = ContainerNode.leaf(windowID: 1)
        let leafB = ContainerNode.leaf(windowID: 2)
        let leafC = ContainerNode.leaf(windowID: 3)
        let vsplit = ContainerNode.split(orientation: .vertical, children: [leafB, leafC])
        let root = ContainerNode.split(orientation: .horizontal, children: [leafA, vsplit])
        tree.setRoot(root)

        // Focus C, then focusParent -> focus is on vsplit
        tree.focusedNodeID = leafC.id
        tree.focusParent()
        #expect(tree.focusedNodeID == vsplit.id)
        #expect(tree.focusedNode?.isSplit == true)

        // Focus left directly from vsplit -> searches parent (root), finds previous sibling leafA
        let target = tree.focusDirection(.left)
        #expect(target == leafA.id)
        #expect(tree.focusedNode?.isLeaf == true)
        #expect(tree.focusedWindowID == 1)
    }

    @Test("focusNext and focusPrev in parent orientation")
    func testFocusNextAndPrev() {
        let tree = ContainerTree(config: .default)
        let leafA = ContainerNode.leaf(windowID: 1)
        let leafB = ContainerNode.leaf(windowID: 2)
        let leafC = ContainerNode.leaf(windowID: 3)
        let root = ContainerNode.split(orientation: .horizontal, children: [leafA, leafB, leafC])
        tree.setRoot(root)

        tree.focusedNodeID = leafA.id
        #expect(tree.focusNext() == leafB.id)
        #expect(tree.focusNext() == leafC.id)
        #expect(tree.focusPrev() == leafB.id)
        #expect(tree.focusPrev() == leafA.id)
    }

    @Test("Node swapping swaps window positions")
    func testNodeSwap() {
        let tree = ContainerTree(config: .default)
        let screen = Rect(x: 0, y: 0, width: 1000, height: 800)
        tree.insertDwindle(windowIDs: [101, 102], in: screen)

        let beforeLayouts = tree.computeLayout(in: screen)
        let leaf1 = tree.findLeaf(by: 101)!
        let leaf2 = tree.findLeaf(by: 102)!

        tree.swapWindows(101, 102)

        let afterLayouts = tree.computeLayout(in: screen)
        let newLeaf1Rect = afterLayouts[leaf1.id]!
        let oldLeaf2Rect = beforeLayouts[leaf2.id]!

        #expect(newLeaf1Rect == oldLeaf2Rect)
    }

    @Test("Window removal collapses singleton split container")
    func testWindowRemoval() {
        let tree = ContainerTree(config: .default)
        let screen = Rect(x: 0, y: 0, width: 1000, height: 800)
        tree.insertDwindle(windowIDs: [101, 102], in: screen)

        tree.remove(windowID: 102)
        #expect(tree.allLeaves().count == 1)
        #expect(tree.root?.isLeaf == true)
        #expect(tree.root?.windowID == 101)
    }

    @Test("Single window insertion preserves sibling container size and avoids flattening")
    func testInsertionPreservesSiblings() {
        let tree = ContainerTree(config: LayoutConfig(padding: LayoutPadding(all: 0), gap: 0))
        let screen = Rect(x: 0, y: 0, width: 1000, height: 800)

        // Start with two windows: Left 500x800, Right 500x800
        tree.insertDwindle(windowIDs: [101, 102], in: screen)

        let initialLayouts = tree.computeLayout(in: screen)
        let leaf1 = tree.findLeaf(by: 101)!
        let leaf2 = tree.findLeaf(by: 102)!
        #expect(initialLayouts[leaf1.id]?.width == 500)
        #expect(initialLayouts[leaf2.id]?.width == 500)

        // Focus window 102 and insert window 103 (e.g. exit fullscreen / new window)
        tree.focusedNodeID = leaf2.id
        tree.insert(windowID: 103, in: screen)

        let newLayouts = tree.computeLayout(in: screen)
        // Window 101 on the left MUST RETAIN its full 500px width!
        #expect(newLayouts[leaf1.id]?.width == 500)
        #expect(newLayouts[leaf1.id]?.height == 800)

        // Window 102 and 103 split the right 500x800 area vertically (500x400 each)
        let leaf3 = tree.findLeaf(by: 103)!
        #expect(newLayouts[leaf2.id]?.width == 500)
        #expect(newLayouts[leaf2.id]?.height == 400)
        #expect(newLayouts[leaf3.id]?.width == 500)
        #expect(newLayouts[leaf3.id]?.height == 400)
    }
}
