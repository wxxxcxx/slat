import Foundation

/// Defines directional padding margins around a layout container or screen.
public struct LayoutPadding: Equatable, Hashable, Codable, Sendable, CustomStringConvertible {
    public var top: Double
    public var bottom: Double
    public var left: Double
    public var right: Double

    public init(
        top: Double = 12.0,
        bottom: Double = 12.0,
        left: Double = 12.0,
        right: Double = 12.0
    ) {
        self.top = top
        self.bottom = bottom
        self.left = left
        self.right = right
    }

    public init(all: Double) {
        self.top = all
        self.bottom = all
        self.left = all
        self.right = all
    }

    public init(horizontal: Double, vertical: Double) {
        self.top = vertical
        self.bottom = vertical
        self.left = horizontal
        self.right = horizontal
    }

    public static let `default` = LayoutPadding()
    public static let zero = LayoutPadding(top: 0, bottom: 0, left: 0, right: 0)

    public var horizontalTotal: Double {
        left + right
    }

    public var verticalTotal: Double {
        top + bottom
    }

    public var description: String {
        "LayoutPadding(top: \(top), bottom: \(bottom), left: \(left), right: \(right))"
    }
}

/// The offscreen corner where windows that do not fit into their containers are parked.
public enum OffscreenCorner: String, Equatable, Hashable, Codable, Sendable, CustomStringConvertible {
    case bottomLeft
    case bottomRight
    case left
    case right

    public var description: String {
        rawValue
    }
}

/// Global visual and geometric configuration for tiling layout and proxy rendering.
public struct LayoutConfig: Equatable, Hashable, Codable, Sendable, CustomStringConvertible {
    /// Screen outer margins inset from visible screen bounds.
    public var padding: LayoutPadding

    /// Spacing between adjacent tiled containers.
    public var gap: Double

    /// Spread distance for the focus backdrop bubble aura extending into the gap.
    public var backdropSpread: Double

    /// Offscreen corner used to park real windows when they drop below minimum size.
    public var offscreenCorner: OffscreenCorner

    /// Minimum container size threshold below which window snapshots are replaced with an icon-only proxy.
    public var iconOnlyThreshold: Size

    /// Refresh interval in milliseconds for background offscreen snapshot updates.
    public var snapshotRefreshIntervalMs: Int

    /// The absolute minimum physical container size allowed when resizing or dragging split handles.
    public var minContainerSize: Size

    /// Corner radius applied to managed windows and focus backdrop bubbles.
    public var windowCornerRadius: Double

    public init(
        padding: LayoutPadding = LayoutPadding(),
        gap: Double = 12.0,
        backdropSpread: Double? = nil,
        offscreenCorner: OffscreenCorner = .bottomRight,
        iconOnlyThreshold: Size = Size(width: 200, height: 150),
        snapshotRefreshIntervalMs: Int = 500,
        minContainerSize: Size = Size(width: 80, height: 80),
        windowCornerRadius: Double = 10.0
    ) {
        self.padding = padding
        self.gap = gap
        self.backdropSpread = backdropSpread ?? (gap / 2.0)
        self.offscreenCorner = offscreenCorner
        self.iconOnlyThreshold = iconOnlyThreshold
        self.snapshotRefreshIntervalMs = snapshotRefreshIntervalMs
        self.minContainerSize = minContainerSize
        self.windowCornerRadius = windowCornerRadius
    }

    public static let `default` = LayoutConfig()

    public var description: String {
        "LayoutConfig(padding: \(padding), gap: \(gap), spread: \(backdropSpread), corner: \(offscreenCorner))"
    }
}
