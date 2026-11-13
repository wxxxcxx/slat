import SpoolOS
import Foundation
import SpoolSettings

/// One `ContainerTree` per macOS Space, plus which Space is active.
///
/// The coordinator used to hold `treesBySpace` and `currentSpaceID` as two loose fields and hand out a
/// lazily created tree through a computed property. Owning the map here means the reconciliation pass
/// can migrate a window between Spaces without exposing the dictionary, and readers get a property
/// instead of a function that might have to build a tree.
///
/// A tree always exists for the active Space: `init` creates the starting Space's tree and `switchTo`
/// creates the destination's, so nothing else ever has to create one.
///
/// `ContainerTree` itself is untouched; this type only decides which tree is current.
@MainActor
final class SpaceTrees {

    private var treesBySpace: [SpaceID: ContainerTree] = [:]

    /// Known Spaces in first-created order, so reconciliation never depends on dictionary iteration.
    private var spaceOrder: [SpaceID] = []

    /// The Space whose tree is the current one.
    private(set) var currentSpaceID: SpaceID

    /// The tree for the active Space.
    private(set) var currentTree: ContainerTree

    init(spaceID: SpaceID, config: LayoutConfig) {
        let tree = ContainerTree(config: config)
        self.currentSpaceID = spaceID
        self.currentTree = tree
        self.treesBySpace[spaceID] = tree
        self.spaceOrder = [spaceID]
    }

    /// Installs a tree as the current Space's tree.
    func replaceCurrentTree(_ tree: ContainerTree) {
        currentTree = tree
        treesBySpace[currentSpaceID] = tree
    }

    /// The tree of another Space, if that Space has been visited already.
    func tree(forSpace spaceID: SpaceID) -> ContainerTree? {
        treesBySpace[spaceID]
    }

    /// Ensures a Space has a tree without making it the current Space.
    ///
    /// Visible-Space reconciliation can use this to prepare every visible tree before layout while the
    /// current Space continues to mean the active display's Space.
    @discardableResult
    func ensureTree(forSpace spaceID: SpaceID, config: LayoutConfig) -> ContainerTree {
        if let existing = treesBySpace[spaceID] {
            return existing
        }
        let tree = ContainerTree(config: config)
        treesBySpace[spaceID] = tree
        spaceOrder.append(spaceID)
        return tree
    }

    /// Every Space with a tree, in first-created order.
    func knownSpaces() -> [(spaceID: SpaceID, tree: ContainerTree)] {
        spaceOrder.compactMap { spaceID in
            treesBySpace[spaceID].map { (spaceID: spaceID, tree: $0) }
        }
    }

    /// Every Known Space whose tree currently contains the window.
    func treesContaining(windowID: WindowID) -> [SpaceID] {
        knownSpaces()
            .filter { $0.tree.contains(windowID: windowID) }
            .map(\.spaceID)
    }

    /// Every Space tree except the active one.
    ///
    /// Used to migrate a window out of the Space it left, and to prune windows that closed while
    /// another Space was showing.
    func otherSpaces() -> [(spaceID: SpaceID, tree: ContainerTree)] {
        treesBySpace
            .filter { $0.key != currentSpaceID }
            .map { (spaceID: $0.key, tree: $0.value) }
    }

    /// Switches the active Space, creating its tree on first visit.
    func switchTo(spaceID: SpaceID, config: LayoutConfig) {
        currentSpaceID = spaceID
        currentTree = ensureTree(forSpace: spaceID, config: config)
    }
}
