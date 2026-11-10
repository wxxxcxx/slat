import Testing
import Foundation
@testable import SpoolKit
@testable import SpoolCore
import SpoolIPC

/// Tests for the `spool layout` wiring: the RPC method name, the shared orientation word
/// table, and the tree orientation flip that the RPC path invokes.
///
/// Window IDs are all in the `4_300_xxx` range on purpose: pure data tests that do not
/// touch AX, CoreGraphics or a live daemon.
@Suite("Layout Command Wiring Tests")
struct LayoutCommandTests {

    // MARK: - 1. RPC method name & uniqueness

    @Test("RPCMethod.layout rawValue is \"layout\" and allCases has no duplicate rawValues")
    func testLayoutMethodRawValueAndUniqueness() {
        #expect(RPCMethod.layout.rawValue == "layout")
        #expect(RPCMethod.allCases.contains(.layout))

        let rawValues = RPCMethod.allCases.map { $0.rawValue }
        let uniqueRawValues = Set(rawValues)
        #expect(uniqueRawValues.count == rawValues.count, "RPCMethod.allCases has duplicate raw values")
    }

    // MARK: - 2. Orientation word parsing

    @Test("Orientation words: valid spellings parsed case-insensitively, illegal spellings rejected")
    func testOrientationWordsParsing() {
        // Legal cases: horizontal and vertical in various casings
        #expect(SplitOrientation.parseCommandWord("horizontal") == .horizontal)
        #expect(SplitOrientation.parseCommandWord("HORIZONTAL") == .horizontal)
        #expect(SplitOrientation.parseCommandWord("Horizontal") == .horizontal)

        #expect(SplitOrientation.parseCommandWord("vertical") == .vertical)
        #expect(SplitOrientation.parseCommandWord("VERTICAL") == .vertical)
        #expect(SplitOrientation.parseCommandWord("Vertical") == .vertical)

        // Illegal / rejected cases
        #expect(SplitOrientation.parseCommandWord("diagonal") == nil)
        #expect(SplitOrientation.parseCommandWord("") == nil)
        #expect(SplitOrientation.parseCommandWord("horiz") == nil)
        #expect(SplitOrientation.parseCommandWord("vert") == nil)
        #expect(SplitOrientation.parseCommandWord("h") == nil)
        #expect(SplitOrientation.parseCommandWord("v") == nil)
        #expect(SplitOrientation.parseCommandWord("4300101") == nil)
    }

    // MARK: - 3. Noop when target already has the orientation

    @Test("noop when target already has orientation: returns false and tree untouched")
    func testSetOrientationNoopLeavesTreeUntouched() {
        let tree = ContainerTree(config: .default)
        let leafA = ContainerNode.leaf(windowID: WindowID(4_300_101))
        let leafB = ContainerNode.leaf(windowID: WindowID(4_300_102))
        let originalRoot = ContainerNode.split(orientation: .horizontal, children: [leafA, leafB])
        tree.setRoot(originalRoot)
        tree.focusedNodeID = leafA.id

        let changed = tree.setOrientation(.horizontal)

        #expect(changed == false)
        #expect(tree.root == originalRoot)
        #expect(tree.root?.orientation == .horizontal)
        #expect(tree.focusedNodeID == leafA.id)
    }

    // MARK: - 4. Valid flip returns true and flips orientation

    @Test("valid flip returns true and flips root orientation, keeping children order and ratios")
    func testSetOrientationValidFlip() {
        let tree = ContainerTree(config: .default)
        let leafA = ContainerNode.leaf(windowID: WindowID(4_300_101))
        let leafB = ContainerNode.leaf(windowID: WindowID(4_300_102))
        let root = ContainerNode.split(orientation: .horizontal,
                                       children: [leafA, leafB],
                                       ratios: [0.25, 0.75])
        tree.setRoot(root)
        tree.focusedNodeID = leafA.id

        let changed = tree.setOrientation(.vertical)

        #expect(changed == true)
        #expect(tree.root?.orientation == .vertical)
        #expect(tree.root?.children.map { $0.windowID } == [WindowID(4_300_101), WindowID(4_300_102)])
        #expect(tree.root?.ratios == [0.25, 0.75])
        #expect(tree.focusedNodeID == leafA.id)
    }

    // MARK: - 5. Focus on a split resolves target to that split's parent

    @Test("focus on split resolves target to parent split")
    func testSetOrientationFocusOnSplitResolvesParent() {
        let tree = ContainerTree(config: .default)
        let leafA = ContainerNode.leaf(windowID: WindowID(4_300_201))
        let leafB = ContainerNode.leaf(windowID: WindowID(4_300_202))
        let leafC = ContainerNode.leaf(windowID: WindowID(4_300_203))
        let middleV = ContainerNode.split(orientation: .vertical, children: [leafB, leafC])
        let rootH = ContainerNode.split(orientation: .horizontal, children: [leafA, middleV])
        tree.setRoot(rootH)
        // Focus is on middleV (a split container, not a leaf)
        tree.focusedNodeID = middleV.id

        // The target is the parent of middleV, which is rootH (horizontal).
        // Since rootH is already horizontal, setOrientation(.horizontal) is a noop.
        let changed = tree.setOrientation(.horizontal)

        #expect(changed == false)
        #expect(tree.root == rootH)
        #expect(tree.root?.orientation == .horizontal)
        #expect(tree.root?.children[1].orientation == .vertical)
        #expect(tree.focusedNodeID == middleV.id)
    }

    // MARK: - 6. Single-leaf tree returns false without crashing

    @Test("single leaf tree has no ancestor split: returns false and does not crash")
    func testSetOrientationSingleLeafTree() {
        let tree = ContainerTree(config: .default)
        let leaf = ContainerNode.leaf(windowID: WindowID(4_300_301))
        tree.setRoot(leaf)
        tree.focusedNodeID = leaf.id

        #expect(tree.setOrientation(.vertical) == false)
        #expect(tree.root == leaf)
        #expect(tree.setOrientation(.horizontal) == false)
        #expect(tree.root == leaf)
        #expect(tree.focusedNodeID == leaf.id)
    }

    // MARK: - 7. Three-level chain flips every ancestor level

    @Test("three-level chain flips every level, distinguishing whole-chain from single-level flip")
    func testSetOrientationThreeLevelChainFlipsEveryLevel() {
        let tree = ContainerTree(config: .default)
        let leafA = ContainerNode.leaf(windowID: WindowID(4_300_401))
        let leafB = ContainerNode.leaf(windowID: WindowID(4_300_402))
        let leafC = ContainerNode.leaf(windowID: WindowID(4_300_403))
        let leafD = ContainerNode.leaf(windowID: WindowID(4_300_404))

        let innerH = ContainerNode.split(orientation: .horizontal, children: [leafC, leafD])
        let middleV = ContainerNode.split(orientation: .vertical, children: [leafB, innerH])
        let rootH = ContainerNode.split(orientation: .horizontal, children: [leafA, middleV])

        tree.setRoot(rootH)
        tree.focusedNodeID = leafC.id

        let changed = tree.setOrientation(.vertical)

        #expect(changed == true)

        // 1. Root split: was .horizontal -> must flip to .vertical, preserving id and children
        #expect(tree.root?.id == rootH.id)
        #expect(tree.root?.orientation == .vertical)
        #expect(tree.root?.children[0].id == leafA.id)
        #expect(tree.root?.children[0].windowID == WindowID(4_300_401))

        // 2. Middle split: was .vertical -> must flip to .horizontal, preserving id and children
        let middle = tree.root?.children[1]
        #expect(middle?.id == middleV.id)
        #expect(middle?.orientation == .horizontal)
        #expect(middle?.children[0].id == leafB.id)
        #expect(middle?.children[0].windowID == WindowID(4_300_402))

        // 3. Inner split: was .horizontal -> must flip to .vertical, preserving id and children
        let inner = middle?.children[1]
        #expect(inner?.id == innerH.id)
        #expect(inner?.orientation == .vertical)
        #expect(inner?.children[0].id == leafC.id)
        #expect(inner?.children[1].id == leafD.id)
        #expect(inner?.children.map { $0.windowID } == [WindowID(4_300_403), WindowID(4_300_404)])

        // 4. Focus remains on leafC
        #expect(tree.focusedNodeID == leafC.id)
    }
}
