import Foundation

/// Represents size constraints for a window (minimum and maximum dimensions) using domain types.
/// Supports independent per-axis constraints (e.g. fixed maximum width with unconstrained height).
public struct WindowLimits: Equatable, Hashable, Codable, Sendable, CustomStringConvertible {
    /// The minimum allowed width, if constrained.
    public var minWidth: Double?

    /// The minimum allowed height, if constrained.
    public var minHeight: Double?

    /// The maximum allowed width, if constrained.
    public var maxWidth: Double?

    /// The maximum allowed height, if constrained.
    public var maxHeight: Double?

    public init(
        minWidth: Double? = nil,
        minHeight: Double? = nil,
        maxWidth: Double? = nil,
        maxHeight: Double? = nil
    ) {
        self.minWidth = minWidth
        self.minHeight = minHeight
        self.maxWidth = maxWidth
        self.maxHeight = maxHeight
    }

    public init(minSize: Size? = nil, maxSize: Size? = nil) {
        self.minWidth = minSize?.width
        self.minHeight = minSize?.height
        self.maxWidth = (maxSize?.width.isFinite == true) ? maxSize?.width : nil
        self.maxHeight = (maxSize?.height.isFinite == true) ? maxSize?.height : nil
    }

    public static let unconstrained = WindowLimits()

    /// Minimum size representation.
    public var minSize: Size? {
        guard minWidth != nil || minHeight != nil else { return nil }
        return Size(width: minWidth ?? 0, height: minHeight ?? 0)
    }

    /// Maximum size representation. Unconstrained axes are represented as `.infinity`.
    public var maxSize: Size? {
        guard maxWidth != nil || maxHeight != nil else { return nil }
        return Size(width: maxWidth ?? .infinity, height: maxHeight ?? .infinity)
    }

    /// Clamps the proposed `Size` within independent width and height bounds.
    public func clamp(_ proposed: Size) -> Size {
        var clampedWidth = proposed.width
        var clampedHeight = proposed.height

        if let minW = minWidth, minW > 0 {
            clampedWidth = max(clampedWidth, minW)
        }
        if let maxW = maxWidth, maxW > 0 {
            clampedWidth = min(clampedWidth, maxW)
        }

        if let minH = minHeight, minH > 0 {
            clampedHeight = max(clampedHeight, minH)
        }
        if let maxH = maxHeight, maxH > 0 {
            clampedHeight = min(clampedHeight, maxH)
        }

        return Size(width: clampedWidth, height: clampedHeight)
    }

    public var description: String {
        let minWStr = minWidth.map { "\(Int($0))" } ?? "none"
        let minHStr = minHeight.map { "\(Int($0))" } ?? "none"
        let maxWStr = maxWidth.map { "\(Int($0))" } ?? "none"
        let maxHStr = maxHeight.map { "\(Int($0))" } ?? "none"
        return "WindowLimits(min: [w: \(minWStr), h: \(minHStr)], max: [w: \(maxWStr), h: \(maxHStr)])"
    }
}
