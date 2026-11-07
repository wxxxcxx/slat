import SpoolKit
import Foundation

/// Manages an i3wm-style Container Tree hierarchy for desktop window layout.
///
/// Supports Container-First geometry, directional navigation, hierarchical focus,
/// active Z-Order dwindle/spiral tiling, and dynamic ratio adjustments.
public final class ContainerTree: @unchecked Sendable, CustomStringConvertible {
    /// The root node of the container tree.
    public private(set) var root: ContainerNode?

    /// The currently focused container node ID (can be a leaf or a parent split container).
    public var focusedNodeID: UUID?

    /// Layout configuration (padding, gap, spread, thresholds).
    public var config: LayoutConfig

    public init(config: LayoutConfig = LayoutConfig()) {
        self.config = config
        self.root = nil
        self.focusedNodeID = nil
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
        if let newRoot, focusedNodeID == nil || findNode(by: focusedNodeID!) == nil {
            focusedNodeID = newRoot.allLeaves().first?.id ?? newRoot.id
        }
    }

    /// Clears the tree completely.
    public func clear() {
        self.root = nil
        self.focusedNodeID = nil
    }

    /// Builds the tree using the Active Z-Order Spiral / Dwindle strategy from DESIGN_SPEC.md §5.3.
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
            case .split(let id, let orientation, let children, _):
                let prunedChildren = children.compactMap { prune(node: $0) }
                if prunedChildren.isEmpty {
                    return nil
                }
                if prunedChildren.count == 1 {
                    // Collapse single-child split container
                    return prunedChildren[0]
                }
                let count = prunedChildren.count
                let ratios = Array(repeating: 1.0 / Double(count), count: count)
                return .split(id: id, orientation: orientation, children: prunedChildren, ratios: ratios)
            }
        }

        self.root = prune(node: currentRoot)

        if focusedNodeID == nodeID {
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
    }

    /// Swaps two windows by their WindowIDs.
    public func swapWindows(_ winA: WindowID, _ winB: WindowID) {
        guard let leafA = findLeaf(by: winA), let leafB = findLeaf(by: winB) else { return }
        swapNodes(idA: leafA.id, idB: leafB.id)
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

    // MARK: - Focus Navigation

    /// Moves focus up to the parent split container (expanding backdrop bubble around all children).
    @discardableResult
    public func focusParent() -> UUID? {
        guard let currentID = focusedNodeID,
              let parent = findParent(of: currentID) else {
            return focusedNodeID
        }
        self.focusedNodeID = parent.id
        return parent.id
    }

    /// Moves focus down into the first leaf child of the current container.
    @discardableResult
    public func focusChild() -> UUID? {
        guard let currentID = focusedNodeID,
              let currentNode = findNode(by: currentID) else {
            return focusedNodeID
        }
        if let firstLeaf = currentNode.allLeaves().first {
            self.focusedNodeID = firstLeaf.id
            return firstLeaf.id
        }
        return currentID
    }

    /// Navigates focus in the specified direction among leaf containers based on geometric centers,
    /// with wrap-around fallback when reaching boundaries.
    @discardableResult
    public func focusDirection(_ direction: Direction, in screenBounds: Rect) -> UUID? {
        let layouts = computeLayout(in: screenBounds)
        let leaves = allLeaves()
        guard leaves.count > 1 else { return focusedNodeID }

        // If currently focused node is a split container, resolve to its first leaf
        var resolvedCurrentID = focusedNodeID ?? leaves.first?.node.id ?? UUID()
        if let focused = focusedNodeID, let node = findNode(by: focused), case .split = node {
            resolvedCurrentID = node.allLeaves().first?.id ?? resolvedCurrentID
        }

        guard let currentRect = layouts[resolvedCurrentID] else { return focusedNodeID }
        let currentCenter = Point(currentRect.midX, currentRect.midY)

        var bestNodeID: UUID? = nil
        var bestDistance: Double = .infinity

        for (leaf, _) in leaves where leaf.id != resolvedCurrentID {
            guard let rect = layouts[leaf.id] else { continue }
            let center = Point(rect.midX, rect.midY)

            let isCandidate: Bool
            switch direction {
            case .left:
                isCandidate = rect.maxX <= currentRect.minX + 5 || center.x < currentCenter.x - 5
            case .right:
                isCandidate = rect.minX >= currentRect.maxX - 5 || center.x > currentCenter.x + 5
            case .up:
                isCandidate = rect.maxY <= currentRect.minY + 5 || center.y < currentCenter.y - 5
            case .down:
                isCandidate = rect.minY >= currentRect.maxY - 5 || center.y > currentCenter.y + 5
            }

            guard isCandidate else { continue }

            let dx = center.x - currentCenter.x
            let dy = center.y - currentCenter.y
            // Weight orthogonal deviation to prefer direct horizontal/vertical neighbors
            let distance: Double
            switch direction {
            case .left, .right:
                distance = abs(dx) + abs(dy) * 2.0
            case .up, .down:
                distance = abs(dy) + abs(dx) * 2.0
            }

            if distance < bestDistance {
                bestDistance = distance
                bestNodeID = leaf.id
            }
        }

        // Wrap-around fallback when reaching the edge of the layout
        if bestNodeID == nil {
            switch direction {
            case .left:
                // Wrap to rightmost leaf
                bestNodeID = leaves
                    .filter { $0.node.id != resolvedCurrentID }
                    .max(by: { (layouts[$0.node.id]?.midX ?? 0) < (layouts[$1.node.id]?.midX ?? 0) })?
                    .node.id
            case .right:
                // Wrap to leftmost leaf
                bestNodeID = leaves
                    .filter { $0.node.id != resolvedCurrentID }
                    .min(by: { (layouts[$0.node.id]?.midX ?? 0) < (layouts[$1.node.id]?.midX ?? 0) })?
                    .node.id
            case .up:
                // Wrap to bottommost leaf
                bestNodeID = leaves
                    .filter { $0.node.id != resolvedCurrentID }
                    .max(by: { (layouts[$0.node.id]?.midY ?? 0) < (layouts[$1.node.id]?.midY ?? 0) })?
                    .node.id
            case .down:
                // Wrap to topmost leaf
                bestNodeID = leaves
                    .filter { $0.node.id != resolvedCurrentID }
                    .min(by: { (layouts[$0.node.id]?.midY ?? 0) < (layouts[$1.node.id]?.midY ?? 0) })?
                    .node.id
            }
        }

        if let bestNodeID {
            self.focusedNodeID = bestNodeID
            return bestNodeID
        }

        return focusedNodeID
    }

    public var description: String {
        guard let root else { return "ContainerTree(empty)" }
        let focusedStr = focusedNodeID.map { "focused: \($0.uuidString.prefix(6))" } ?? "no-focus"
        return "ContainerTree(\(focusedStr), root: \(root))"
    }
}
