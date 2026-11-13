import Testing
import Foundation
@testable import SpoolOS
@testable import SpoolCore
import SpoolSettings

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

    @Test("Removing a middle slot keeps the surviving slots' original ratios and identities")
    func testWindowRemovalPreservesSurvivingRatios() {
        let tree = ContainerTree(config: .default)
        let leafA = ContainerNode.leaf(windowID: 101)
        let leafB = ContainerNode.leaf(windowID: 102)
        let leafC = ContainerNode.leaf(windowID: 103)
        let rootID = UUID()
        tree.setRoot(
            ContainerNode.split(
                orientation: .horizontal,
                children: [leafA, leafB, leafC],
                ratios: [0.2, 0.3, 0.5],
                id: rootID
            )
        )

        tree.remove(windowID: 102)

        #expect(tree.root?.id == rootID)
        #expect(tree.root?.children.map(\.id) == [leafA.id, leafC.id])
        let ratios = tree.root?.ratios ?? []
        #expect(ratios.count == 2)
        #expect(abs(ratios[0] - 2.0 / 7.0) < 0.000_000_000_001)
        #expect(abs(ratios[1] - 5.0 / 7.0) < 0.000_000_000_001)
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

    // MARK: - Directional Swap (`ContainerTree.swapDirection`)
    //
    // Traceability: this task's task book (the `swapDirection` behaviour contract) plus
    // AeroSpace's `SwapCommand.swift` and `moveWithMouse.swift:85-96`.

    @Test("swapDirection: horizontal siblings exchange slots, focus stays on the moved window")
    func testSwapDirectionHorizontalSiblings() {
        let tree = ContainerTree(config: .default)
        let leafA = ContainerNode.leaf(windowID: 1)
        let leafB = ContainerNode.leaf(windowID: 2)
        tree.setRoot(ContainerNode.split(orientation: .horizontal, children: [leafA, leafB]))
        tree.focusedNodeID = leafA.id

        let swapped = tree.swapDirection(.right)

        // Returned pair is the source window first, the partner window second.
        #expect(swapped?.0 == WindowID(1))
        #expect(swapped?.1 == WindowID(2))
        // Children order in the root split flips: [A, B] -> [B, A].
        #expect(tree.root?.children.map { $0.windowID } == [WindowID(2), WindowID(1)])
        // Focus follows the window: it still names A's node ID.
        #expect(tree.focusedNodeID == leafA.id)
        #expect(tree.focusedWindowID == WindowID(1))
    }

    @Test("swapDirection: vertical siblings exchange slots")
    func testSwapDirectionVerticalSiblings() {
        let tree = ContainerTree(config: .default)
        let leafA = ContainerNode.leaf(windowID: 1)
        let leafB = ContainerNode.leaf(windowID: 2)
        tree.setRoot(ContainerNode.split(orientation: .vertical, children: [leafA, leafB]))
        tree.focusedNodeID = leafA.id

        let swapped = tree.swapDirection(.down)

        #expect(swapped?.0 == WindowID(1))
        #expect(swapped?.1 == WindowID(2))
        #expect(tree.root?.children.map { $0.windowID } == [WindowID(2), WindowID(1)])
        #expect(tree.focusedNodeID == leafA.id)
    }

    @Test("swapDirection: split target descends along focus stack (hsplit[ A, vsplit[ B, C ] ])")
    func testSwapDirectionCrossLevel() {
        let tree = ContainerTree(config: .default)
        let leafA = ContainerNode.leaf(windowID: 1)
        let leafB = ContainerNode.leaf(windowID: 2)
        let leafC = ContainerNode.leaf(windowID: 3)
        let vsplit = ContainerNode.split(orientation: .vertical, children: [leafB, leafC])
        tree.setRoot(ContainerNode.split(orientation: .horizontal, children: [leafA, vsplit]))
        tree.focusedNodeID = leafA.id

        let swapped = tree.swapDirection(.right)

        // The neighbour is the vsplit; `descendFocused` picks its focus-stack head, which is
        // the first child B by default.
        #expect(swapped?.0 == WindowID(1))
        #expect(swapped?.1 == WindowID(2))
        // B now sits in the root split's first slot...
        #expect(tree.root?.children.first?.windowID == WindowID(2))
        // ...and A lives inside the vsplit, as its first child.
        let newVSplit = tree.root?.children.last
        #expect(newVSplit?.orientation == .vertical)
        #expect(newVSplit?.children.first?.windowID == WindowID(1))
        #expect(newVSplit?.children.first?.id == leafA.id)
        #expect(newVSplit?.children.last?.windowID == WindowID(3))
        // Focus still names A's node ID, now located inside the vsplit.
        #expect(tree.focusedNodeID == leafA.id)
    }

    @Test("swapDirection: at the edge with focusWrapping .off nothing moves")
    func testSwapDirectionEdgeWithWrappingOff() {
        let tree = ContainerTree(config: LayoutConfig(focusWrapping: .off))
        let leafA = ContainerNode.leaf(windowID: 1)
        let leafB = ContainerNode.leaf(windowID: 2)
        let root = ContainerNode.split(orientation: .horizontal, children: [leafA, leafB])
        tree.setRoot(root)
        tree.focusedNodeID = leafB.id

        let swapped = tree.swapDirection(.right)

        #expect(swapped == nil)
        // The whole tree is unchanged.
        #expect(tree.root == root)
        #expect(tree.root?.children.map { $0.windowID } == [WindowID(1), WindowID(2)])
        #expect(tree.focusedNodeID == leafB.id)
    }

    @Test("swapDirection: at the edge with focusWrapping .on wraps to the other end")
    func testSwapDirectionEdgeWithWrappingOn() {
        let tree = ContainerTree(config: LayoutConfig(focusWrapping: .on))
        let leafA = ContainerNode.leaf(windowID: 1)
        let leafB = ContainerNode.leaf(windowID: 2)
        tree.setRoot(ContainerNode.split(orientation: .horizontal, children: [leafA, leafB]))
        tree.focusedNodeID = leafB.id

        let swapped = tree.swapDirection(.right)

        // `getTreeNext` already returns the wrap candidate, so the partner is A.
        #expect(swapped?.0 == WindowID(2))
        #expect(swapped?.1 == WindowID(1))
        #expect(tree.root?.children.map { $0.windowID } == [WindowID(2), WindowID(1)])
        #expect(tree.focusedNodeID == leafB.id)
    }

    @Test("swapDirection: ratios stay bound to slots, not to windows")
    func testSwapDirectionRatiosFollowSlots() {
        let tree = ContainerTree(config: .default)
        let leafA = ContainerNode.leaf(windowID: 1)
        let leafB = ContainerNode.leaf(windowID: 2)
        tree.setRoot(ContainerNode.split(orientation: .horizontal,
                                        children: [leafA, leafB],
                                        ratios: [0.7, 0.3]))
        tree.focusedNodeID = leafA.id

        _ = tree.swapDirection(.right)

        // AeroSpace `SwapCommand.swift`: `adaptiveWeight` follows the slot, not the window.
        #expect(tree.root?.ratios == [0.7, 0.3])
        // A moved into slot index 1 (which still owns 0.3), B into slot index 0 (0.7).
        #expect(tree.root?.children.map { $0.windowID } == [WindowID(2), WindowID(1)])
        #expect(tree.root?.children[1].id == leafA.id)
        #expect(tree.root?.children[0].id == leafB.id)
    }

    @Test("swapDirection: direction that matches no axis has no neighbour")
    func testSwapDirectionAxisMismatch() {
        let tree = ContainerTree(config: .default)
        let leafA = ContainerNode.leaf(windowID: 1)
        let leafB = ContainerNode.leaf(windowID: 2)
        let root = ContainerNode.split(orientation: .horizontal, children: [leafA, leafB])
        tree.setRoot(root)
        tree.focusedNodeID = leafA.id

        let swapped = tree.swapDirection(.up)

        // Inside a horizontal split there is no vertical sibling, and no vertical ancestor.
        #expect(swapped == nil)
        #expect(tree.root == root)
    }
    // MARK: - setOrientation (orientation flip)
    //
    // Traceability: this task book (the `setOrientation` contract) plus AeroSpace's
    // `LayoutCommand.swift` (target resolution / `changeTilingLayout`),
    // `Sources/AppBundle/tree/TilingContainer.swift:46-57` (`changeOrientation`: early return
    // on equal orientation, otherwise flip `parentsWithSelf`), and
    // `docs/guide.adoc#normalization` ("Containers that nest into each other must have
    // opposite orientations").

    @Test("setOrientation: single level flips the root, keeping child order and ratios")
    func testSetOrientationSingleLevel() {
        let tree = ContainerTree(config: .default)
        let leafA = ContainerNode.leaf(windowID: 1)
        let leafB = ContainerNode.leaf(windowID: 2)
        tree.setRoot(ContainerNode.split(orientation: .horizontal,
                                        children: [leafA, leafB],
                                        ratios: [0.7, 0.3]))
        tree.focusedNodeID = leafA.id

        let changed = tree.setOrientation(.vertical)

        #expect(changed == true)
        #expect(tree.root?.orientation == .vertical)
        // Children order and ratios are untouched: only the orientation field changed.
        #expect(tree.root?.children.map { $0.windowID } == [WindowID(1), WindowID(2)])
        #expect(tree.root?.children.map { $0.id } == [leafA.id, leafB.id])
        #expect(tree.root?.ratios == [0.7, 0.3])
    }

    @Test("setOrientation: noop on an already-matching target leaves the tree untouched")
    func testSetOrientationNoopLeavesTreeUntouched() {
        let tree = ContainerTree(config: .default)
        let leafA = ContainerNode.leaf(windowID: 1)
        let leafB = ContainerNode.leaf(windowID: 2)
        let root = ContainerNode.split(orientation: .horizontal, children: [leafA, leafB])
        tree.setRoot(root)
        tree.focusedNodeID = leafA.id

        let changed = tree.setOrientation(.horizontal)

        // AeroSpace `TilingContainer.swift:47-48` returns before touching anything; this is
        // an early return, not a double flip.
        #expect(changed == false)
        #expect(tree.root?.id == root.id)
        #expect(tree.root == root)
        #expect(tree.root?.orientation == .horizontal)
        #expect(tree.focusedNodeID == leafA.id)
    }

    @Test("setOrientation: flips the whole ancestor chain, not just the nearest split")
    func testSetOrientationFlipsWholeChain() {
        let tree = ContainerTree(config: .default)
        let leafA = ContainerNode.leaf(windowID: 1)
        let leafB = ContainerNode.leaf(windowID: 2)
        let leafC = ContainerNode.leaf(windowID: 3)
        let inner = ContainerNode.split(orientation: .vertical, children: [leafB, leafC])
        tree.setRoot(ContainerNode.split(orientation: .horizontal, children: [leafA, inner]))
        tree.focusedNodeID = leafB.id

        let changed = tree.setOrientation(.horizontal)

        #expect(changed == true)
        // Target (the nearest split above B) was vertical, requested horizontal -> flip.
        #expect(tree.root?.orientation == .vertical)
        // Every ancestor above the target flips too: hsplit -> vsplit, vsplit -> hsplit.
        #expect(tree.root?.children[1].orientation == .horizontal)
        // Invariant: adjacent levels still have opposite orientations
        // (AeroSpace `docs/guide.adoc#normalization`).
        #expect(tree.root?.orientation != tree.root?.children[1].orientation)
        // Structure (node identities, children order) is untouched.
        #expect(tree.root?.children.map { $0.id } == [leafA.id, inner.id])
        #expect(tree.root?.children[1].children.map { $0.id } == [leafB.id, leafC.id])
    }

    @Test("setOrientation: focusedNodeID keeps the same node identity")
    func testSetOrientationPreservesFocus() {
        let tree = ContainerTree(config: .default)
        let leafA = ContainerNode.leaf(windowID: 1)
        let leafB = ContainerNode.leaf(windowID: 2)
        let leafC = ContainerNode.leaf(windowID: 3)
        let inner = ContainerNode.split(orientation: .vertical, children: [leafB, leafC])
        tree.setRoot(ContainerNode.split(orientation: .horizontal, children: [leafA, inner]))
        tree.focusedNodeID = leafC.id
        let focusBefore = tree.focusedNodeID

        _ = tree.setOrientation(.horizontal)

        // Focus must name the exact same node identity before and after the flip.
        #expect(tree.focusedNodeID == focusBefore)
        #expect(tree.focusedNodeID == leafC.id)
        #expect(tree.findNode(by: leafC.id) != nil)
    }

    @Test("setOrientation: a single-leaf tree has no parent container to flip")
    func testSetOrientationSingleLeafTreeIsNoop() {
        let tree = ContainerTree(config: .default)
        let onlyLeaf = ContainerNode.leaf(windowID: 1)
        tree.setRoot(onlyLeaf)
        tree.focusedNodeID = onlyLeaf.id

        let changed = tree.setOrientation(.vertical)

        #expect(changed == false)
        #expect(tree.root == onlyLeaf)
        #expect(tree.root?.orientation == nil)
        #expect(tree.focusedNodeID == onlyLeaf.id)
    }

    @Test("setOrientation: three-level chain flips every level")
    func testSetOrientationThreeLevelChain() {
        let tree = ContainerTree(config: .default)
        let leafA = ContainerNode.leaf(windowID: 1)
        let leafB = ContainerNode.leaf(windowID: 2)
        let leafC = ContainerNode.leaf(windowID: 3)
        let leafD = ContainerNode.leaf(windowID: 4)
        let innerH = ContainerNode.split(orientation: .horizontal, children: [leafC, leafD])
        let middleV = ContainerNode.split(orientation: .vertical, children: [leafB, innerH])
        tree.setRoot(ContainerNode.split(orientation: .horizontal, children: [leafA, middleV]))
        tree.focusedNodeID = leafC.id

        let changed = tree.setOrientation(.vertical)

        #expect(changed == true)
        // Root hsplit -> vsplit.
        #expect(tree.root?.orientation == .vertical)
        // Middle vsplit -> hsplit.
        #expect(tree.root?.children[1].orientation == .horizontal)
        // Target (nearest split above C, the inner hsplit) -> vsplit.
        #expect(tree.root?.children[1].children[1].orientation == .vertical)
        // Every adjacent pair is still opposite.
        #expect(tree.root?.orientation != tree.root?.children[1].orientation)
        #expect(tree.root?.children[1].orientation != tree.root?.children[1].children[1].orientation)
        // No child order / ratio drift.
        #expect(tree.root?.children[1].children[1].children.map { $0.id } == [leafC.id, leafD.id])
    }

    @Test("setOrientation: four-level chain flips every level, ratios byte-for-byte identical")
    func testSetOrientationFourLevelChain() {
        let tree = ContainerTree(config: .default)
        let leafA = ContainerNode.leaf(windowID: 1)
        let leafB = ContainerNode.leaf(windowID: 2)
        let leafC = ContainerNode.leaf(windowID: 3)
        let leafD = ContainerNode.leaf(windowID: 4)
        let leafE = ContainerNode.leaf(windowID: 5)

        // Raw `.split` case (not the `ContainerNode.split` factory) so the ratios stay verbatim:
        // every level here sums to a value other than 1.0, and the factory would re-normalize
        // each one. A rebuild that went through the factory would therefore be visible below.
        let level4 = ContainerNode.split(id: UUID(),
                                         orientation: .horizontal,
                                         children: [leafD, leafE],
                                         ratios: [2.0, 1.0])
        let level3 = ContainerNode.split(id: UUID(),
                                         orientation: .vertical,
                                         children: [leafC, level4],
                                         ratios: [3.0, 1.0])
        let level2 = ContainerNode.split(id: UUID(),
                                         orientation: .horizontal,
                                         children: [leafB, level3],
                                         ratios: [1.0, 2.0])
        let level1 = ContainerNode.split(id: UUID(),
                                         orientation: .vertical,
                                         children: [leafA, level2],
                                         ratios: [1.0, 3.0])
        tree.setRoot(level1)
        tree.focusedNodeID = leafD.id
        let focusBefore = tree.focusedNodeID

        let changed = tree.setOrientation(.vertical)

        #expect(changed == true)
        // Walk the four split levels from the root down to the deepest one.
        guard let split1 = tree.root, case .split = split1 else {
            Issue.record("root must still be a split container")
            return
        }
        let split2 = split1.children[1]
        let split3 = split2.children[1]
        let split4 = split3.children[1]

        // All four levels flipped: vsplit -> hsplit, hsplit -> vsplit, vsplit -> hsplit, hsplit -> vsplit.
        #expect(split1.orientation == .horizontal)
        #expect(split2.orientation == .vertical)
        #expect(split3.orientation == .horizontal)
        #expect(split4.orientation == .vertical)

        // Ratios byte-for-byte unchanged on every level (no factory re-normalization).
        #expect(split1.ratios == [1.0, 3.0])
        #expect(split2.ratios == [1.0, 2.0])
        #expect(split3.ratios == [3.0, 1.0])
        #expect(split4.ratios == [2.0, 1.0])

        // Children order unchanged, level by level.
        #expect(split1.children.map { $0.id } == [leafA.id, level2.id])
        #expect(split2.children.map { $0.id } == [leafB.id, level3.id])
        #expect(split3.children.map { $0.id } == [leafC.id, level4.id])
        #expect(split4.children.map { $0.id } == [leafD.id, leafE.id])

        // Every adjacent pair of levels is still opposite.
        #expect(split1.orientation != split2.orientation)
        #expect(split2.orientation != split3.orientation)
        #expect(split3.orientation != split4.orientation)

        // Focus still names the exact same node identity.
        #expect(tree.focusedNodeID == focusBefore)
        #expect(tree.focusedNodeID == leafD.id)
        #expect(tree.findNode(by: leafD.id) != nil)
    }

    @Test("setOrientation: focus on a split resolves the target to that split's parent")
    func testSetOrientationFocusOnSplitResolvesParentAsTarget() {
        let tree = ContainerTree(config: .default)
        let leafA = ContainerNode.leaf(windowID: 1)
        let leafB = ContainerNode.leaf(windowID: 2)
        let leafC = ContainerNode.leaf(windowID: 3)
        let middleV = ContainerNode.split(orientation: .vertical, children: [leafB, leafC])
        tree.setRoot(ContainerNode.split(orientation: .horizontal, children: [leafA, middleV]))
        // The user pressed `focus parent`; focus now rests on the split container itself.
        tree.focusedNodeID = middleV.id

        // The root hsplit is already horizontal, so the call is a noop. This is the
        // discriminating assertion: had the code used the *focused* split as the target,
        // the target would be vertical, differ from the requested horizontal, and return true.
        #expect(tree.setOrientation(.horizontal) == false)
        #expect(tree.root?.orientation == .horizontal)
        #expect(tree.root?.children[1].orientation == .vertical)

        // Now ask for the orientation the root does not have: only the target (= root hsplit)
        // and its ancestors flip, so the focused vsplit keeps its orientation.
        #expect(tree.setOrientation(.vertical) == true)
        #expect(tree.root?.orientation == .vertical)
        // Proof that the chain started at the root, not at the focused vsplit.
        #expect(tree.root?.children[1].orientation == .vertical)
        #expect(tree.focusedNodeID == middleV.id)
    }
}
