import Foundation

/// State of one window-size bound.
///
/// `unknown` is intentionally distinct from `unbounded`: a missing read is not evidence that the
/// application has no limit. Every minimum/maximum axis keeps its own state so a partial read never
/// discards the values that were obtained successfully.
public enum SizeBound: Equatable, Hashable, Codable, Sendable, CustomStringConvertible {
    case unknown
    case unbounded
    case finite(Double)

    public var finiteValue: Double? {
        guard case .finite(let value) = self else { return nil }
        return value
    }

    public var isUnknown: Bool {
        self == .unknown
    }

    public var description: String {
        switch self {
        case .unknown: return "unknown"
        case .unbounded: return "unbounded"
        case .finite(let value): return "\(value)"
        }
    }
}

/// Represents the four independent size constraints for a window.
///
/// The default value is four `unknown` bounds, not "unconstrained". A caller must either supply a
/// finite value or explicitly mark a bound as unbounded once absence of that limit has been confirmed.
public struct WindowLimits: Equatable, Hashable, Codable, Sendable, CustomStringConvertible {
    public var minWidth: SizeBound
    public var minHeight: SizeBound
    public var maxWidth: SizeBound
    public var maxHeight: SizeBound

    /// A fresh read that produced no usable bound values.
    public init() {
        self.minWidth = .unknown
        self.minHeight = .unknown
        self.maxWidth = .unknown
        self.maxHeight = .unknown
    }

    /// Fully explicit four-bound snapshot.
    public init(
        minWidth: SizeBound,
        minHeight: SizeBound,
        maxWidth: SizeBound,
        maxHeight: SizeBound
    ) {
        self.minWidth = minWidth
        self.minHeight = minHeight
        self.maxWidth = maxWidth
        self.maxHeight = maxHeight
    }

    /// Compatibility initializer for existing fixtures and adapters.
    ///
    /// `nil` means the old caller explicitly established "no constraint", so it maps to
    /// `.unbounded`; production reads that fail must use `WindowLimits()` or the explicit
    /// four-bound initializer with `.unknown` instead.
    public init(
        minWidth: Double,
        minHeight: Double,
        maxWidth: Double? = nil,
        maxHeight: Double? = nil
    ) {
        self.minWidth = .finite(minWidth)
        self.minHeight = .finite(minHeight)
        self.maxWidth = maxWidth.map(SizeBound.finite) ?? .unbounded
        self.maxHeight = maxHeight.map(SizeBound.finite) ?? .unbounded
    }

    public init(minSize: Size?, maxSize: Size? = nil) {
        self.minWidth = minSize.map { .finite($0.width) } ?? .unknown
        self.minHeight = minSize.map { .finite($0.height) } ?? .unknown
        self.maxWidth = maxSize.map { $0.width.isFinite ? .finite($0.width) : .unbounded } ?? .unknown
        self.maxHeight = maxSize.map { $0.height.isFinite ? .finite($0.height) : .unbounded } ?? .unknown
    }

    /// Explicitly confirmed absence of all four limits.
    public static let unconstrained = WindowLimits(
        minWidth: .unbounded,
        minHeight: .unbounded,
        maxWidth: .unbounded,
        maxHeight: .unbounded
    )

    public var hasUnknownBounds: Bool {
        minWidth.isUnknown || minHeight.isUnknown || maxWidth.isUnknown || maxHeight.isUnknown
    }

    /// Converts a read snapshot into the values used by the four-state evaluator.
    ///
    /// An unknown minimum uses the current frame as a conservative provisional lower bound. Unknown
    /// maximums remain unbounded for the current pass; growing beyond an app maximum is clamped down
    /// by the app and cannot create the same "window larger than its container" failure as an unknown
    /// minimum. The source snapshot remains untouched so retry scheduling can still see the unknowns.
    public func effectiveForLayout(currentFrame: Rect?) -> WindowLimits {
        var effective = self
        if minWidth == .unknown, let currentFrame {
            effective.minWidth = .finite(currentFrame.width)
        }
        if minHeight == .unknown, let currentFrame {
            effective.minHeight = .finite(currentFrame.height)
        }
        if maxWidth == .unknown {
            effective.maxWidth = .unbounded
        }
        if maxHeight == .unknown {
            effective.maxHeight = .unbounded
        }
        return effective
    }

    /// Conservative field-by-field merge of two sources. Unknown never overwrites a known value;
    /// finite minima choose the larger bound and finite maxima choose the smaller bound.
    public func merged(with other: WindowLimits) -> WindowLimits {
        WindowLimits(
            minWidth: Self.mergeMinimum(minWidth, other.minWidth),
            minHeight: Self.mergeMinimum(minHeight, other.minHeight),
            maxWidth: Self.mergeMaximum(maxWidth, other.maxWidth),
            maxHeight: Self.mergeMaximum(maxHeight, other.maxHeight)
        )
    }

    public var minSize: Size? {
        guard !minWidth.isUnknown, !minHeight.isUnknown else { return nil }
        return Size(
            width: minWidth.finiteValue ?? 0,
            height: minHeight.finiteValue ?? 0
        )
    }

    public var maxSize: Size? {
        guard !maxWidth.isUnknown, !maxHeight.isUnknown else { return nil }
        return Size(
            width: maxWidth.finiteValue ?? .infinity,
            height: maxHeight.finiteValue ?? .infinity
        )
    }

    /// Clamps the proposed size only against bounds that are explicitly finite.
    public func clamp(_ proposed: Size) -> Size {
        var clampedWidth = proposed.width
        var clampedHeight = proposed.height

        if let minW = minWidth.finiteValue, minW > 0 {
            clampedWidth = max(clampedWidth, minW)
        }
        if let maxW = maxWidth.finiteValue, maxW > 0 {
            clampedWidth = min(clampedWidth, maxW)
        }
        if let minH = minHeight.finiteValue, minH > 0 {
            clampedHeight = max(clampedHeight, minH)
        }
        if let maxH = maxHeight.finiteValue, maxH > 0 {
            clampedHeight = min(clampedHeight, maxH)
        }

        return Size(width: clampedWidth, height: clampedHeight)
    }

    public var description: String {
        "WindowLimits(min: [w: \(minWidth), h: \(minHeight)], max: [w: \(maxWidth), h: \(maxHeight)])"
    }

    private static func mergeMinimum(_ lhs: SizeBound, _ rhs: SizeBound) -> SizeBound {
        switch (lhs, rhs) {
        case (.unknown, _): return rhs
        case (_, .unknown): return lhs
        case (.finite(let left), .finite(let right)): return .finite(max(left, right))
        case (.finite(let value), .unbounded), (.unbounded, .finite(let value)): return .finite(value)
        case (.unbounded, .unbounded): return .unbounded
        }
    }

    private static func mergeMaximum(_ lhs: SizeBound, _ rhs: SizeBound) -> SizeBound {
        switch (lhs, rhs) {
        case (.unknown, _): return rhs
        case (_, .unknown): return lhs
        case (.finite(let left), .finite(let right)): return .finite(min(left, right))
        case (.finite(let value), .unbounded), (.unbounded, .finite(let value)): return .finite(value)
        case (.unbounded, .unbounded): return .unbounded
        }
    }
}
