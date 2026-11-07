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
        let nextRight = tree.focusDirection(.right, in: screen)
        #expect(nextRight == leaf2ID)

        let nextLeft = tree.focusDirection(.left, in: screen)
        #expect(nextLeft == leaf1ID)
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
