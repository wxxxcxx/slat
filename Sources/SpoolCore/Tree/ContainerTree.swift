import SpoolOS
import Foundation
import SpoolSettings

/// Manages an i3wm-style Container Tree hierarchy for desktop window layout.
///
/// Supports Container-First geometry, directional navigation, hierarchical focus,
/// active Z-Order dwindle/spiral tiling, and dynamic ratio adjustments.
public final class ContainerTree: @unchecked Sendable, CustomStringConvertible {
    /// The root node of the container tree.
    public private(set) var root: ContainerNode?

    /// The currently focused container node ID (can be a leaf or a parent split container).
    public var focusedNodeID: UUID? {
        didSet {
            if let focusedNodeID {
                recordFocus(focusedNodeID)
            }
        }
    }

    /// Focus history stack per split container ID, ordered from most-recently focused child to least-recently focused.
    /// Matches i3's `focus_head` TAILQ per container (data.h:742-746, con.c:250-274).
    public private(set) var focusStack: [UUID: [UUID]] = [:]

    /// Layout configuration (padding, gap, spread, thresholds).
    public var config: LayoutConfig

    public init(config: LayoutConfig = LayoutConfig()) {
        self.config = config
        self.root = nil
        self.focusedNodeID = nil
        self.focusStack = [:]
    }

    // MARK: - Layout Computation

    /// Computes the exact screen geometry for all containers given the screen bounds.
    ///
    /// Respects the screen padding (insetting from `screenBounds`) and gaps between sibling nodes.
    public func computeLayout(in screenBounds: Rect) -> [UUID: Rect] {
        guard let root = root else { return [:] }

        let paddedRect = Rect(
            x: screenBounds.x + config.padding.left,
            y: screenBounds.y + config.padding.top,
            width: max(0, screenBounds.width - config.padding.horizontalTotal),
            height: max(0, screenBounds.height - config.padding.verticalTotal)
        )

        return root.computeLayout(in: paddedRect, gap: config.gap)
    }

    // MARK: - Tree Queries

    /// Returns the currently focused container node, if any.
    public var focusedNode: ContainerNode? {
        guard let focusedNodeID else { return nil }
        return root?.findNode(by: focusedNodeID)
    }

    /// Returns the window ID associated with the focused node if it is a leaf.
    public var focusedWindowID: WindowID? {
        focusedNode?.windowID
    }

    /// Finds a node by its UUID.
    public func findNode(by id: UUID) -> ContainerNode? {
        root?.findNode(by: id)
    }

    /// Finds the leaf node containing the specified `WindowID`.
    public func findLeaf(by windowID: WindowID) -> ContainerNode? {
        root?.findLeaf(by: windowID)
    }

    /// Returns true if this tree contains a leaf with the given WindowID.
    public func contains(windowID: WindowID) -> Bool {
        root?.contains(windowID: windowID) == true
    }

    /// Finds the parent split node of a given node ID.
    public func findParent(of childID: UUID) -> ContainerNode? {
        guard let root = root else { return nil }
        return findParent(in: root, of: childID)
    }

    private func findParent(in current: ContainerNode, of targetID: UUID) -> ContainerNode? {
        switch current {
        case .leaf:
            return nil
        case .split(_, _, let children, _):
            for child in children {
                if child.id == targetID {
                    return current
                }
                if let found = findParent(in: child, of: targetID) {
                    return found
                }
            }
            return nil
        }
    }

    /// Returns all leaf nodes and their contained window IDs.
    public func allLeaves() -> [(node: ContainerNode, windowID: WindowID)] {
        guard let root = root else { return [] }
        return root.allLeaves().compactMap { leaf in
            guard let wID = leaf.windowID else { return nil }
            return (leaf, wID)
        }
    }

    /// Returns all window IDs currently managed by the tree.
    public var allWindowIDs: [WindowID] {
        root?.allWindowIDs() ?? []
    }

    // MARK: - Tree Construction & Mutation

    /// Sets the root container node directly.
    public func setRoot(_ newRoot: ContainerNode?) {
        self.root = newRoot
        cleanupFocusStack()
        if let newRoot, focusedNodeID == nil || findNode(by: focusedNodeID!) == nil {
            focusedNodeID = newRoot.allLeaves().first?.id ?? newRoot.id
        } else if let focusedNodeID {
            recordFocus(focusedNodeID)
        }
    }

    /// Clears the tree completely.
    public func clear() {
        self.root = nil
        self.focusedNodeID = nil
        self.focusStack.removeAll()
    }

    /// Builds the tree using the Active Z-Order Spiral / Dwindle strategy from `.scratch/layout-core/spec.md` §8.1.
    ///
    /// - W1 (most active window) takes full screen.
    /// - For each next window Wk, splits the previous container along its longer edge:
    ///   - If W >= H -> Horizontal split (left / right).
    ///   - If H > W -> Vertical split (top / bottom).
    public func insertDwindle(windowIDs: [WindowID], in screenBounds: Rect) {
        guard !windowIDs.isEmpty else {
            clear()
            return
        }

        let paddedRect = Rect(
            x: screenBounds.x + config.padding.left,
            y: screenBounds.y + config.padding.top,
            width: max(0, screenBounds.width - config.padding.horizontalTotal),
            height: max(0, screenBounds.height - config.padding.verticalTotal)
        )

        // 1. First window occupies entire screen area
        let firstNode = ContainerNode.leaf(windowID: windowIDs[0])
        self.root = firstNode
        self.focusedNodeID = firstNode.id

        guard windowIDs.count > 1 else { return }

        // 2. Successively insert windows by auto-splitting the last placed node along longer edge
        var lastPlacedNodeID = firstNode.id

        for i in 1..<windowIDs.count {
            let nextWinID = windowIDs[i]
            let layouts = root!.computeLayout(in: paddedRect, gap: config.gap)
            guard let targetRect = layouts[lastPlacedNodeID],
                  let targetNode = root!.findNode(by: lastPlacedNodeID) else {
                continue
            }

            // Longer edge heuristic: W >= H -> horizontal split, else vertical split
            let orientation: SplitOrientation = targetRect.width >= targetRect.height ? .horizontal : .vertical
            let newNode = ContainerNode.leaf(windowID: nextWinID)

            let splitNode = ContainerNode.split(
                orientation: orientation,
                children: [targetNode, newNode],
                ratios: [0.5, 0.5]
            )

            self.root = root!.replacingNode(id: lastPlacedNodeID, with: splitNode)
            lastPlacedNodeID = newNode.id
        }

        // Initial focus rests on W1 (the most active window before launch)
        self.focusedNodeID = firstNode.id
    }

    /// Inserts a new window next to the currently focused node (or root if tree is empty).
    public func insert(
        windowID: WindowID,
        targetNodeID: UUID? = nil,
        orientation proposedOrientation: SplitOrientation? = nil,
        in screenBounds: Rect? = nil
    ) {
        let newNode = ContainerNode.leaf(windowID: windowID)

        guard let currentRoot = root else {
            self.root = newNode
            self.focusedNodeID = newNode.id
            return
        }

        let targetID = targetNodeID ?? focusedNodeID ?? currentRoot.allLeaves().first?.id ?? currentRoot.id
        guard let targetNode = currentRoot.findNode(by: targetID) else {
            // Target not found, wrap root with new node
            let bounds = screenBounds ?? Rect(x: 0, y: 0, width: 1440, height: 900)
            let defaultOrientation: SplitOrientation = bounds.width >= bounds.height ? .horizontal : .vertical
            let split = ContainerNode.split(
                orientation: proposedOrientation ?? defaultOrientation,
                children: [currentRoot, newNode],
                ratios: [0.5, 0.5]
            )
            self.root = split
            self.focusedNodeID = newNode.id
            return
        }

        // Determine orientation: if proposed is provided, use it;
        // otherwise, use the longer edge heuristic based on target's layout geometry
        let orientation: SplitOrientation
        if let proposed = proposedOrientation {
            orientation = proposed
        } else if let screenBounds = screenBounds {
            let layouts = computeLayout(in: screenBounds)
            if let targetRect = layouts[targetID] {
                orientation = targetRect.width >= targetRect.height ? .horizontal : .vertical
            } else {
                orientation = .horizontal
            }
        } else {
            orientation = .horizontal
        }

        // Local binary split: Always split the target node 50/50 along its longer edge (or proposed orientation).
        // This strictly preserves all surrounding sibling containers and their ratios, preventing
        // the entire desktop from degenerating into narrow parallel vertical or horizontal stripes.
        let split = ContainerNode.split(
            orientation: orientation,
            children: [targetNode, newNode],
            ratios: [0.5, 0.5]
        )
        self.root = currentRoot.replacingNode(id: targetID, with: split)

        self.focusedNodeID = newNode.id
    }

    /// Removes a window from the tree, collapsing singleton splits.
    public func remove(windowID: WindowID) {
        guard let leaf = findLeaf(by: windowID) else { return }
        remove(nodeID: leaf.id)
    }

    /// Removes a node by its UUID and cleans up the tree hierarchy.
    public func remove(nodeID: UUID) {
        guard let currentRoot = root else { return }

        if currentRoot.id == nodeID {
            self.root = nil
            self.focusedNodeID = nil
            return
        }

        func prune(node: ContainerNode) -> ContainerNode? {
            switch node {
            case .leaf(let id, _):
                return id == nodeID ? nil : node
            case .split(let id, let orientation, let children, let ratios):
                var prunedChildren: [ContainerNode] = []
                var survivingRatios: [Double] = []
                for (index, child) in children.enumerated() {
                    guard let pruned = prune(node: child) else { continue }
                    prunedChildren.append(pruned)
                    survivingRatios.append(ratios[index])
                }
                if prunedChildren.isEmpty {
                    return nil
                }
                if prunedChildren.count == 1 {
                    // Collapse single-child split container
                    return prunedChildren[0]
                }
                let total = survivingRatios.reduce(0.0, +)
                let normalized = total > 0
                    ? survivingRatios.map { $0 / total }
                    : Array(repeating: 1.0 / Double(prunedChildren.count), count: prunedChildren.count)
                return .split(
                    id: id,
                    orientation: orientation,
                    children: prunedChildren,
                    ratios: normalized
                )
            }
        }

        self.root = prune(node: currentRoot)
        cleanupFocusStack()

        if focusedNodeID == nodeID || (focusedNodeID != nil && findNode(by: focusedNodeID!) == nil) {
            focusedNodeID = root?.allLeaves().first?.id ?? root?.id
        }
    }

    /// Swaps the positions of two container nodes in the tree.
    public func swapNodes(idA: UUID, idB: UUID) {
        guard idA != idB,
              let root = root,
              let nodeA = root.findNode(by: idA),
              let nodeB = root.findNode(by: idB) else {
            return
        }

        self.root = root.swappingNodes(idA: idA, idB: idB, nodeA: nodeA, nodeB: nodeB)
        cleanupFocusStack()
    }

    /// Swaps two windows by their WindowIDs.
    public func swapWindows(_ winA: WindowID, _ winB: WindowID) {
        guard let leafA = findLeaf(by: winA), let leafB = findLeaf(by: winB) else { return }
        swapNodes(idA: leafA.id, idB: leafB.id)
    }

    /// Swaps the focused window with the nearest window in `direction`.
    ///
    /// Returns the two window IDs that were exchanged, or nil when nothing moved.
    ///
    /// Traceability: this task book (the `swapDirection` contract) plus AeroSpace's
    /// `SwapCommand.swift` and `moveWithMouse.swift:85-96`.
    ///
    /// - The directional search reuses `getTreeNext(from:direction:)`, so
    ///   `focusWrapping` needs no second implementation here: `.off` returns nil at an
    ///   edge (tree untouched), while `.on` / `.workspace` / `.force` already return the
    ///   wrap candidate (`firstWrap`) from that method.
    /// - The target is resolved to a leaf with `descendFocused`, and the exchange is
    ///   done by `swapNodes(idA:idB:)`, which already calls `cleanupFocusStack()`.
    /// - `focusedNodeID` is deliberately left unchanged: focus follows the window, so
    ///   after A moves into B's slot the focus still names A's node ID.
    /// - `ratios` stay bound to slots, not windows: `ContainerNode.swappingNodes`
    ///   rebuilds the split with the original `ratios` array, matching AeroSpace's
    ///   `adaptiveWeight`-follows-slot semantics.
    @discardableResult
    public func swapDirection(_ direction: Direction) -> (WindowID, WindowID)? {
        guard let focusedID = focusedNodeID,
              let focusedNode = findNode(by: focusedID) else {
            return nil
        }

        guard let targetNode = getTreeNext(from: focusedNode, direction: direction) else {
            // Edge of the tree with wrapping disabled (or no neighbour on this axis).
            return nil
        }

        // con_activate(con_descend_focused(next)): a split target exchanges with its focused leaf.
        let targetLeaf = descendFocused(targetNode)
        // A split source (focusParent state) exchanges through its own focused leaf so the
        // returned pair is always window IDs.
        let sourceLeaf = descendFocused(focusedNode)

        guard sourceLeaf.id != targetLeaf.id,
              let sourceWindow = sourceLeaf.windowID,
              let targetWindow = targetLeaf.windowID else {
            return nil
        }

        swapNodes(idA: sourceLeaf.id, idB: targetLeaf.id)
        // `swapNodes` already ran `cleanupFocusStack()`; calling it again would be a no-op.
        return (sourceWindow, targetWindow)
    }


    /// Flips the orientation of the nearest tiling ancestor of the focused node,
    /// and of every ancestor above it, up to the root.
    ///
    /// Returns true when something changed, false when the target already had the
    /// requested orientation (or there was nothing to flip).
    ///
    /// Traceability: this task book (the `setOrientation` contract) plus AeroSpace's
    /// `LayoutCommand.swift` (`changeTilingLayout` resolves the node and calls
    /// `parent.changeOrientation(...)`) and `TilingContainer.swift:46-57`
    /// (`changeOrientation`: early return on equal orientation, then
    /// `parentsWithSelf.filterIsInstance(of: TilingContainer.self).forEach { $0._orientation.flip() }`),
    /// and `docs/guide.adoc#normalization`
    /// ("Containers that nest into each other must have opposite orientations").
    ///
    /// - Target resolution: `window.nearestAliveTilingParent()` in AeroSpace equals
    ///   `findParent(of: focusedNodeID)` here. A leaf has no orientation of its own,
    ///   and the target is never the focused node itself: when the user pressed
    ///   `focus parent` and focus rests on a split container, the target is that
    ///   split's *parent*, exactly like AeroSpace, which only ever resolves the
    ///   parent of a window.
    /// - Noop safety: when the target already has the requested orientation the
    ///   method returns `false` before touching the tree. It does not "flip twice",
    ///   so ratios, children order and node identities are untouched.
    /// - Why the whole ancestor chain flips instead of just the target: the tree is
    ///   `hsplit[ A, vsplit[ B, C ] ]`. Flipping only the inner level yields
    ///   `hsplit[ A, hsplit[ B, C ] ]`, a horizontal split nested in a horizontal
    ///   split, which degenerates geometrically. Flipping the chain yields
    ///   `vsplit[ A, hsplit[ B, C ] ]`. Flipping every level preserves one
    ///   invariant: the orientation relation between two adjacent levels stays the
    ///   same (opposite stays opposite, equal stays equal), which is exactly
    ///   AeroSpace's normalization rule quoted above.
    /// - Only the `orientation` field changes: children order and `ratios` are
    ///   rebuilt verbatim (the raw `.split` case is used instead of the
    ///   `ContainerNode.split` factory, so ratios are not re-normalized), and
    ///   `focusedNodeID` keeps pointing at the same node identity.
    @discardableResult
    public func setOrientation(_ orientation: SplitOrientation) -> Bool {
        // The `case .split` pattern is part of the entry guard on purpose: `findParent(of:)`
        // can only ever return a split container (`ContainerTree.swift`, `findParent(in:of:)`
        // has a single `return current` inside the `.split` branch), so unwrapping the
        // orientation here keeps the type contract in one place instead of asserting it
        // one guard later through the optional `target.orientation`.
        guard let focusedID = focusedNodeID,
              let target = findParent(of: focusedID),
              case .split(_, let targetOrientation, _, _) = target else {
            // No focus, focus not in the tree, or a single-leaf tree: there is no
            // split container above the focused node to flip.
            return false
        }

        // AeroSpace `TilingContainer.swift:47-48`: `if orientation == targetOrientation { return }`.
        // Deliberately an early return: the tree is not modified at all.
        guard targetOrientation != orientation else {
            return false
        }

        // Collect the target and every split ancestor above it, up to the root.
        // The walk holds the `ContainerNode` itself and only asks for the parent once per
        // level: the previous version re-ran `findNode(by:)` and `findParent(of:)` — two
        // root-down traversals — for every level of the chain.
        var chain: Set<UUID> = []
        var cursor: ContainerNode? = target
        while let current = cursor {
            guard current.isSplit else { break }
            chain.insert(current.id)
            cursor = findParent(of: current.id)
        }

        guard let currentRoot = root, !chain.isEmpty else { return false }

        // Same pattern as `swapNodes`: rebuild the tree, then call `cleanupFocusStack()`.
        self.root = ContainerTree.rebuilding(currentRoot, flippingOrientationOf: chain)
        cleanupFocusStack()
        return true
    }

    /// Rebuilds `node`, flipping `orientation` on every split whose ID is in `flipping`,
    /// and returning leaves untouched.
    private static func rebuilding(_ node: ContainerNode, flippingOrientationOf flipping: Set<UUID>) -> ContainerNode {
        switch node {
        case .leaf:
            return node
        case .split(let id, let orientation, let children, let ratios):
            let newChildren = children.map { rebuilding($0, flippingOrientationOf: flipping) }
            let newOrientation = flipping.contains(id) ? flipped(orientation) : orientation
            // Raw enum case (not `ContainerNode.split(...)`) so `ratios` are kept byte-for-byte
            // instead of being re-normalized by the factory.
            return .split(id: id, orientation: newOrientation, children: newChildren, ratios: ratios)
        }
    }

    /// `horizontal <-> vertical`.
    private static func flipped(_ orientation: SplitOrientation) -> SplitOrientation {
        orientation == .horizontal ? .vertical : .horizontal
    }

    /// Adjusts the ratio between adjacent children in a split container.
    public func adjustRatio(
        splitNodeID: UUID,
        leftIndex: Int,
        delta: Double,
        minSize: Size = Size(width: 80, height: 80),
        parentRect: Rect
    ) {
        guard let root = root,
              let splitNode = root.findNode(by: splitNodeID),
              case .split(let id, let orientation, let children, let ratios) = splitNode,
              leftIndex >= 0, leftIndex + 1 < children.count else {
            return
        }

        let rightIndex = leftIndex + 1
        var newRatios = ratios

        let totalDimension = orientation == .horizontal ? parentRect.width : parentRect.height
        let minRatio = totalDimension > 0 ? (minSize.width / totalDimension) : 0.05

        let currentLeft = newRatios[leftIndex]
        let currentRight = newRatios[rightIndex]
        let combined = currentLeft + currentRight

        var proposedLeft = currentLeft + delta
        proposedLeft = max(minRatio, min(combined - minRatio, proposedLeft))
        let proposedRight = combined - proposedLeft

        newRatios[leftIndex] = proposedLeft
        newRatios[rightIndex] = proposedRight

        let newSplit = ContainerNode.split(
            orientation: orientation,
            children: children,
            ratios: newRatios,
            id: id
        )

        self.root = root.replacingNode(id: id, with: newSplit)
    }

    // MARK: - Focus History & Stack (i3 focus_head semantics)

    /// Prunes stale split container keys and removed child node IDs from the focus stack.
    private func cleanupFocusStack() {
        guard let root = root else {
            focusStack.removeAll()
            return
        }
        func collectNodeIDs(from node: ContainerNode, into set: inout Set<UUID>) {
            set.insert(node.id)
            for child in node.children {
                collectNodeIDs(from: child, into: &set)
            }
        }
        var liveIDs = Set<UUID>()
        collectNodeIDs(from: root, into: &liveIDs)

        focusStack = focusStack.filter { liveIDs.contains($0.key) }
        for (k, v) in focusStack {
            focusStack[k] = v.filter { liveIDs.contains($0) }
        }
    }

    /// Updates the focus history stack for all ancestors of `nodeID` up to the root container.
    /// Equivalent to i3's `con_focus` (src/con.c:250-274) which moves the active container to the head of
    /// its parent's `focus_head` list recursively.
    public func recordFocus(_ nodeID: UUID) {
        guard let root = root, root.contains(id: nodeID) else { return }
        var currentID = nodeID
        while let parent = findParent(of: currentID) {
            guard case .split(let parentID, _, let children, _) = parent else { break }
            var currentList = focusStack[parentID] ?? []
            currentList.removeAll(where: { $0 == currentID })
            currentList.insert(currentID, at: 0)
            for child in children {
                if !currentList.contains(child.id) {
                    currentList.append(child.id)
                }
            }
            let childIDs = Set(children.map { $0.id })
            currentList = currentList.filter { childIDs.contains($0) }
            focusStack[parentID] = currentList
            currentID = parentID
        }
    }

    /// Descends along the focus stack starting from `node` until reaching a leaf container.
    /// Matches i3's `con_descend_focused` (src/con.c:1693-1699).
    public func descendFocused(_ node: ContainerNode) -> ContainerNode {
        var current = node
        while case .split(let splitID, _, let children, _) = current {
            guard !children.isEmpty else { break }
            let order = focusStack[splitID] ?? []
            if let topID = order.first(where: { id in children.contains(where: { $0.id == id }) }),
               let next = children.first(where: { $0.id == topID }) {
                current = next
            } else {
                current = children[0]
            }
        }
        return current
    }

    // MARK: - Focus Navigation

    /// Moves focus up to the parent split container (expanding backdrop bubble around all children).
    /// Updates the focus stack for all ancestors above the parent.
    @discardableResult
    public func focusParent() -> UUID? {
        guard let currentID = focusedNodeID,
              let parent = findParent(of: currentID) else {
            return focusedNodeID
        }
        self.focusedNodeID = parent.id
        return parent.id
    }

    /// Moves focus to the focus-stack top child of the current container, then
    /// descends to a leaf.
    ///
    /// i3's `level_down` (src/tree.c:409-429) stops at that child even when it is
    /// a split container, because i3 can put X input focus on the split's frame
    /// (src/x.c:1398-1401). macOS has no focusable frame for a container, so
    /// Spool continues along the same focus stack to a leaf. The focus-stack
    /// path is identical; only the final resting node differs.
    @discardableResult
    public func focusChild() -> UUID? {
        guard let currentID = focusedNodeID,
              let currentNode = findNode(by: currentID) else {
            return focusedNodeID
        }
        guard currentNode.isSplit else {
            return currentID
        }
        let leaf = descendFocused(currentNode)
        self.focusedNodeID = leaf.id
        return leaf.id
    }

    /// Finds the next container node in the given direction according to i3's tree-walking algorithm.
    /// Matches `get_tree_next` from i3's `src/tree.c:503-587`.
    ///
    /// - Loops upward along the container hierarchy towards root.
    /// - Evaluates parents where `parent.children.count > 1` and `parent.orientation == orientation_from_direction`.
    ///   Orientation mapping:
    ///   - .horizontal -> HORIZ (i3 also maps tabbed -> HORIZ; Spool has neither stacked nor tabbed, so horizontal split is HORIZ)
    ///   - .vertical -> VERT (i3 also maps stacked -> VERT)
    /// - Checks previous (BEFORE, for left/up) or next (AFTER, for right/down) sibling in `children` order.
    /// - If no immediate sibling exists, records `first_wrap` (lowest level / innermost) and continues upward.
    /// - Evaluates `focus_wrapping`:
    ///   - .force: returns wrap immediately from the first matching parent (ensures focus never escapes the parent).
    ///   - .on / .workspace: records lowest-level wrap candidate; returns it if no sibling found upon reaching root.
    ///   - .off: does not wrap; returns nil if no sibling exists along the path.
    /// - Cross-monitor output hop (`get_tree_next_workspace`) in i3 is a documented no-op for single monitor.
    public func getTreeNext(from startNode: ContainerNode, direction: Direction) -> ContainerNode? {
        guard let root = root else { return nil }

        // con_orientation(parent): .horizontal -> HORIZ, .vertical -> VERT.
        // orientation_from_direction: left/right -> HORIZ, up/down -> VERT.
        let targetOrientation: SplitOrientation = (direction == .left || direction == .right) ? .horizontal : .vertical
        // position_from_direction: left/up -> BEFORE, right/down -> AFTER.
        let isBefore = (direction == .left || direction == .up)

        var current = startNode
        var firstWrap: ContainerNode? = nil

        // Loop upward while current node is not the root (workspace equivalent in single-monitor Spool).
        while current.id != root.id {
            guard let parent = findParent(of: current.id) else { break }

            if parent.children.count > 1, parent.orientation == targetOrientation {
                let siblings = parent.children
                guard let currentIndex = siblings.firstIndex(where: { $0.id == current.id }) else {
                    break
                }

                let next: ContainerNode?
                if isBefore {
                    next = (currentIndex > 0) ? siblings[currentIndex - 1] : nil
                } else {
                    next = (currentIndex + 1 < siblings.count) ? siblings[currentIndex + 1] : nil
                }

                if let next {
                    return next
                }

                // Sibling not found in this direction; compute wrap candidate.
                // BEFORE (left/up) wraps to the last child; AFTER (right/down) wraps to the first child.
                let wrap: ContainerNode? = isBefore ? siblings.last : siblings.first

                switch config.focusWrapping {
                case .force:
                    // i3 src/tree.c:566-573:
                    // 'force' should always return to ensure focus doesn't leave the parent.
                    // If next exists (e.g. blocked by fullscreen in i3), returns nil; otherwise returns wrap.
                    // In Spool without fullscreen restrictions, next was nil so return wrap.
                    return wrap
                case .workspace, .on:
                    // Record lowest-level (first encountered) wrap candidate and never overwrite it.
                    if firstWrap == nil {
                        firstWrap = wrap
                    }
                case .off:
                    // In 'off' mode, do not record wrap candidate; continue climbing.
                    break
                }
            }

            current = parent
        }

        // Reached the root without an immediate sibling.
        // In i3, when reaching workspace level:
        // - FOCUS_WRAPPING_WORKSPACE: returns first_wrap (never hops outputs).
        // - FOCUS_WRAPPING_ON (default): attempts get_tree_next_workspace;
        //   on single-monitor setup (or if cross-output hop fails), it falls back to first_wrap.
        //   Spool is single-monitor, so cross-output search is a documented no-op.
        // - FOCUS_WRAPPING_OFF: returns nil (no focus change).
        // - FOCUS_WRAPPING_FORCE: already returned inside the loop.
        switch config.focusWrapping {
        case .on, .workspace:
            return firstWrap
        case .off, .force:
            return nil
        }
    }

    /// Navigates focus in the specified direction according to i3wm's tree-walking algorithm.
    ///
    /// Replaces the previous geometric algorithm entirely.
    /// Sibling order follows the `children` array directly without coordinates, distances, or tolerance.
    /// After finding the target node, calls `descendFocused` to ensure focus always lands on a leaf.
    @discardableResult
    public func focusDirection(_ direction: Direction) -> UUID? {
        guard let currentID = focusedNodeID,
              let currentNode = findNode(by: currentID) else {
            return focusedNodeID
        }

        guard let targetNode = getTreeNext(from: currentNode, direction: direction) else {
            // Target not found (or wrapping disabled); focus remains unchanged.
            return focusedNodeID
        }

        // con_activate(con_descend_focused(next)): descend along focus stack to active leaf.
        let targetLeaf = descendFocused(targetNode)
        self.focusedNodeID = targetLeaf.id
        return targetLeaf.id
    }

    /// Moves focus to the next sibling in the parent container's orientation.
    /// Matches i3's `focus next` (`src/commands.c:1299-1317`).
    @discardableResult
    public func focusNext() -> UUID? {
        guard let currentID = focusedNodeID,
              let parent = findParent(of: currentID),
              let orientation = parent.orientation else {
            return focusedNodeID
        }
        let dir: Direction = (orientation == .horizontal) ? .right : .down
        return focusDirection(dir)
    }

    /// Moves focus to the previous sibling in the parent container's orientation.
    /// Matches i3's `focus prev` (`src/commands.c:1299-1317`).
    @discardableResult
    public func focusPrev() -> UUID? {
        guard let currentID = focusedNodeID,
              let parent = findParent(of: currentID),
              let orientation = parent.orientation else {
            return focusedNodeID
        }
        let dir: Direction = (orientation == .horizontal) ? .left : .up
        return focusDirection(dir)
    }

    public var description: String {
        guard let root else { return "ContainerTree(empty)" }
        let focusedStr = focusedNodeID.map { "focused: \($0.uuidString.prefix(6))" } ?? "no-focus"
        return "ContainerTree(\(focusedStr), root: \(root))"
    }
}
