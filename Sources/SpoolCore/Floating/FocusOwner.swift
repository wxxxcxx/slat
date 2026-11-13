import SpoolOS
import Foundation

/// Who currently holds focus: a node in the Container Tree, or a window in the
/// floating layer.
///
/// One sum type rather than two optionals, because "which layer has focus" is a
/// single fact. Two separate optionals would let both be set at once, and the
/// compiler would not catch it.
///
/// Spec: `.scratch/floating-layer/spec.md` §7.3.
public enum FocusOwner: Equatable, Hashable, Sendable, CustomStringConvertible {
    /// Focus sits on a container in the Container Tree (a leaf, or a split selected
    /// by `focus parent`).
    case tiling(UUID)

    /// Focus sits on a window in the floating layer.
    case floating(WindowID)

    /// Focus belongs to neither layer — nothing is managed yet.
    case none

    public var description: String {
        switch self {
        case .tiling(let id): return "tiling(\(id.uuidString.prefix(6)))"
        case .floating(let id): return "floating(\(id.rawValue))"
        case .none: return "none"
        }
    }

    public var isFloating: Bool {
        if case .floating = self { return true }
        return false
    }

    public var floatingWindowID: WindowID? {
        if case .floating(let id) = self { return id }
        return nil
    }

    public var tilingNodeID: UUID? {
        if case .tiling(let id) = self { return id }
        return nil
    }
}
