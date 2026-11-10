import Testing
import Foundation
@testable import SpoolKit
@testable import SpoolCore
import SpoolSettings
import SpoolIPC

/// Tests for the `spool swap` wiring: the RPC method name, the shared direction word
/// table, and the directional swap that the `direction` form reaches.
///
/// Window IDs are all in the `4_200_xxx` range on purpose: a hard-coded ID that happens
/// to match a window open on the machine running the tests once caused a real defect in
/// this repository. Nothing here touches AX, CoreGraphics or a live daemon — every case
/// is pure data.
@Suite("Swap Command Wiring Tests")
struct SwapCommandTests {

    // MARK: - RPC method name

    /// `RPCMethod.swap` is the wire name shared by both `swap` forms. Renaming the case
    /// would silently break every already-installed CLI, so the raw value is pinned here.
    @Test("RPCMethod.swap still serialises as \"swap\"")
    func testSwapMethodRawValue() {
        #expect(RPCMethod.swap.rawValue == "swap")
        // Both forms travel over that one name; no `swapDirection` method may appear.
        #expect(RPCMethod.allCases.contains(RPCMethod.swap))
        #expect(RPCMethod.allCases.allSatisfy { $0.rawValue != "swapDirection" })
    }

    // MARK: - Direction words

    /// The 8 accepted spellings, in every letter case. `Direction.parseCommandWord` is the
    /// single table; `SpoolServer.parseDirection` in the `spool` target only delegates to
    /// it (that target is not a test dependency, so the delegation itself is unverified
    /// here — the table it delegates to is what these cases pin).
    @Test("Direction words: all 8 aliases are accepted, case-insensitively")
    func testDirectionWordsAccepted() {
        let expected: [(String, Direction)] = [
            ("left", .left), ("h", .left),
            ("right", .right), ("l", .right),
            ("up", .up), ("k", .up),
            ("down", .down), ("j", .down),
        ]

        for (word, direction) in expected {
            #expect(Direction.parseCommandWord(word) == direction, "lowercase '\(word)'")
            #expect(Direction.parseCommandWord(word.uppercased()) == direction, "uppercase '\(word)'")
            #expect(Direction.parseCommandWord(word.capitalized) == direction, "capitalised '\(word)'")
        }
    }

    @Test("Direction words: illegal spellings are rejected")
    func testDirectionWordsRejected() {
        #expect(Direction.parseCommandWord("diagonal") == nil)
        #expect(Direction.parseCommandWord("") == nil)
        #expect(Direction.parseCommandWord("leftt") == nil)
        // A bare window ID must not look like a direction: `spool swap 4200123` is the CLI's
        // job to reject, and the shared table must not disagree with it.
        #expect(Direction.parseCommandWord("4200123") == nil)
    }

    // MARK: - swapDirection through the tree (the `direction` RPC path)

    /// `focusWrapping == .off` at the tree edge: no neighbour, `nil` returned, tree untouched.
    @Test("swapDirection at the edge with focusWrapping .off: nil, tree unchanged")
    func testSwapDirectionEdgeReturnsNil() {
        let tree = ContainerTree(config: LayoutConfig(focusWrapping: .off))
        let leafA = ContainerNode.leaf(windowID: WindowID(4_200_101))
        let leafB = ContainerNode.leaf(windowID: WindowID(4_200_102))
        let originalRoot = ContainerNode.split(orientation: .horizontal, children: [leafA, leafB])
        tree.setRoot(originalRoot)
        tree.focusedNodeID = leafB.id

        let swapped = tree.swapDirection(.right)

        #expect(swapped == nil)
        // Same root value, same child order, same focus: nothing changed at all.
        #expect(tree.root == originalRoot)
        #expect(tree.root?.children.map { $0.windowID } == [WindowID(4_200_101), WindowID(4_200_102)])
        #expect(tree.focusedNodeID == leafB.id)
    }

    /// A neighbour exists: the pair comes back in (source, partner) order and the children
    /// really swap slots, which is what the `windowA` / `windowB` RPC response reports.
    @Test("swapDirection with a neighbour: returns (A, B) and swaps the slots")
    func testSwapDirectionWithNeighbour() {
        let tree = ContainerTree(config: LayoutConfig(focusWrapping: .off))
        let leafA = ContainerNode.leaf(windowID: WindowID(4_200_201))
        let leafB = ContainerNode.leaf(windowID: WindowID(4_200_202))
        tree.setRoot(ContainerNode.split(orientation: .horizontal, children: [leafA, leafB]))
        tree.focusedNodeID = leafA.id

        let swapped = tree.swapDirection(.right)

        #expect(swapped?.0 == WindowID(4_200_201))
        #expect(swapped?.1 == WindowID(4_200_202))
        #expect(tree.root?.children.map { $0.windowID } == [WindowID(4_200_202), WindowID(4_200_201)])
        // Focus follows the window into the new slot, still naming A's node.
        #expect(tree.focusedWindowID == WindowID(4_200_201))
        #expect(tree.focusedNodeID == leafA.id)
    }
}
