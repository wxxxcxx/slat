import SpoolKit
import Foundation

/// Orientation for splitting a container in the layout tree.
public enum SplitOrientation: String, Equatable, Hashable, Codable, Sendable, CustomStringConvertible {
    /// Horizontal split: children are laid out side-by-side from left to right.
    case horizontal

    /// Vertical split: children are stacked vertically from top to bottom.
    case vertical

    public var description: String {
        rawValue
    }
}

/// Navigation direction across containers in the layout tree.
public enum Direction: String, Equatable, Hashable, Codable, Sendable, CustomStringConvertible {
    case left
    case right
    case up
    case down

    public var description: String {
        rawValue
    }
}

/// A node in an i3wm-style Container Tree.
///
/// Can either be a `.leaf` node containing a single window, or a `.split` node
/// containing an array of child containers and their fractional size ratios.
public indirect enum ContainerNode: Identifiable, Equatable, Hashable, Codable, Sendable, CustomStringConvertible {
    case leaf(id: UUID, windowID: WindowID)
    case split(id: UUID, orientation: SplitOrientation, children: [ContainerNode], ratios: [Double])

    // MARK: - Properties

    public var id: UUID {
        switch self {
        case .leaf(let id, _):
            return id
        case .split(let id, _, _, _):
            return id
        }
    }

    public var isLeaf: Bool {
        switch self {
        case .leaf:
            return true
        case .split:
            return false
        }
    }

    public var isSplit: Bool {
        switch self {
        case .leaf:
            return false
        case .split:
            return true
        }
    }

    public var windowID: WindowID? {
        switch self {
        case .leaf(_, let windowID):
            return windowID
        case .split:
            return nil
        }
    }

    public var orientation: SplitOrientation? {
        switch self {
        case .leaf:
            return nil
        case .split(_, let orientation, _, _):
            return orientation
        }
    }

    public var children: [ContainerNode] {
        switch self {
        case .leaf:
            return []
        case .split(_, _, let children, _):
            return children
        }
    }

    public var ratios: [Double] {
        switch self {
        case .leaf:
            return []
        case .split(_, _, _, let ratios):
            return ratios
        }
    }

    // MARK: - Factory Constructors

    public static func leaf(windowID: WindowID, id: UUID = UUID()) -> ContainerNode {
        .leaf(id: id, windowID: windowID)
    }

    public static func split(
        orientation: SplitOrientation,
        children: [ContainerNode],
        ratios: [Double]? = nil,
        id: UUID = UUID()
    ) -> ContainerNode {
        let count = children.count
        let finalRatios: [Double]
        if let ratios, ratios.count == count, !ratios.isEmpty {
            let sum = ratios.reduce(0.0, +)
            finalRatios = sum > 0 ? ratios.map { $0 / sum } : Array(repeating: 1.0 / Double(count), count: count)
        } else {
            finalRatios = count > 0 ? Array(repeating: 1.0 / Double(count), count: count) : []
        }
        return .split(id: id, orientation: orientation, children: children, ratios: finalRatios)
    }

    // MARK: - Search and Query Helpers

    /// Finds a node by its unique UUID.
    public func findNode(by targetID: UUID) -> ContainerNode? {
        if id == targetID {
            return self
        }
        for child in children {
            if let found = child.findNode(by: targetID) {
                return found
            }
        }
        return nil
    }

    /// Finds a leaf node holding the specified WindowID.
    public func findLeaf(by winID: WindowID) -> ContainerNode? {
        switch self {
        case .leaf(_, let wID):
            return wID == winID ? self : nil
        case .split(_, _, let children, _):
            for child in children {
                if let found = child.findLeaf(by: winID) {
                    return found
                }
            }
            return nil
        }
    }

    /// Returns all leaf nodes within this subtree.
    public func allLeaves() -> [ContainerNode] {
        switch self {
        case .leaf:
            return [self]
        case .split(_, _, let children, _):
            return children.flatMap { $0.allLeaves() }
        }
    }

    /// Returns all window IDs present in this subtree.
    public func allWindowIDs() -> [WindowID] {
        allLeaves().compactMap { $0.windowID }
    }

    /// Returns true if this subtree contains a node with the given UUID.
    public func contains(id targetID: UUID) -> Bool {
        findNode(by: targetID) != nil
    }

    /// Returns true if this subtree contains a leaf with the given WindowID.
    public func contains(windowID: WindowID) -> Bool {
        findLeaf(by: windowID) != nil
    }

    // MARK: - Replacement / Mutation Helpers

    /// Returns a new subtree where the node with `targetID` is replaced by `newNode`.
    public func replacingNode(id targetID: UUID, with newNode: ContainerNode) -> ContainerNode {
        if id == targetID {
            return newNode
        }
        switch self {
        case .leaf:
            return self
        case .split(let sID, let orientation, let children, let ratios):
            let newChildren = children.map { $0.replacingNode(id: targetID, with: newNode) }
            return .split(id: sID, orientation: orientation, children: newChildren, ratios: ratios)
        }
    }

    /// Returns a new subtree where two nodes are atomically swapped.
    public func swappingNodes(idA: UUID, idB: UUID, nodeA: ContainerNode, nodeB: ContainerNode) -> ContainerNode {
        if id == idA {
            return nodeB
        }
        if id == idB {
            return nodeA
        }
        switch self {
        case .leaf:
            return self
        case .split(let sID, let orientation, let children, let ratios):
            let newChildren = children.map { $0.swappingNodes(idA: idA, idB: idB, nodeA: nodeA, nodeB: nodeB) }
            return .split(id: sID, orientation: orientation, children: newChildren, ratios: ratios)
        }
    }

    // MARK: - Layout Computation

    /// Recursively computes geometry for all leaf containers and intermediate split containers.
    public func computeLayout(in boundingBox: Rect, gap: Double) -> [UUID: Rect] {
        var result: [UUID: Rect] = [:]
        result[id] = boundingBox

        switch self {
        case .leaf:
            return result

        case .split(_, let orientation, let children, let ratios):
            guard !children.isEmpty else { return result }

            if children.count == 1 {
                let childResult = children[0].computeLayout(in: boundingBox, gap: gap)
                result.merge(childResult) { (_, new) in new }
                return result
            }

            let count = children.count
            let totalGaps = Double(count - 1) * gap
            let sumRatios = ratios.reduce(0.0, +)
            let normRatios = sumRatios > 0
                ? ratios.map { $0 / sumRatios }
                : Array(repeating: 1.0 / Double(count), count: count)

            switch orientation {
            case .horizontal:
                let totalChildrenWidth = max(0, boundingBox.width - totalGaps)
                var currentX = boundingBox.x

                for i in 0..<count {
                    let childWidth = totalChildrenWidth * normRatios[i]
                    let childRect = Rect(
                        x: currentX,
                        y: boundingBox.y,
                        width: childWidth,
                        height: boundingBox.height
                    )
                    let childResult = children[i].computeLayout(in: childRect, gap: gap)
                    result.merge(childResult) { (_, new) in new }
                    currentX += childWidth + gap
                }

            case .vertical:
                let totalChildrenHeight = max(0, boundingBox.height - totalGaps)
                var currentY = boundingBox.y

                for i in 0..<count {
                    let childHeight = totalChildrenHeight * normRatios[i]
                    let childRect = Rect(
                        x: boundingBox.x,
                        y: currentY,
                        width: boundingBox.width,
                        height: childHeight
                    )
                    let childResult = children[i].computeLayout(in: childRect, gap: gap)
                    result.merge(childResult) { (_, new) in new }
                    currentY += childHeight + gap
                }
            }

            return result
        }
    }

    public var description: String {
        switch self {
        case .leaf(let id, let windowID):
            return "Leaf(\(id.uuidString.prefix(6)), win: \(windowID))"
        case .split(let id, let orientation, let children, let ratios):
            let ratiosStr = ratios.map { String(format: "%.2f", $0) }.joined(separator: ", ")
            return "Split(\(id.uuidString.prefix(6)), \(orientation), ratios: [\(ratiosStr)], children: \(children.count))"
        }
    }
}
