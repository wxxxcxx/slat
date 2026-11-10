import SpoolKit
import Foundation

/// Represents the four rendering states of a tiled window defined in .scratch/layout-core/spec.md §3.
public enum WindowTileState: Equatable, Hashable, Sendable, CustomStringConvertible {
    /// State 1: Normal (完美平铺)
    /// The container fits the window without exceeding limits. The real window occupies the exact container rect.
    case normal(frame: Rect)

    /// State 2: Centered (受限居中)
    /// The container exceeds the window's `maxWidth` or `maxHeight`.
    /// The real window takes the constrained dimensions and is centered inside the container rect.
    case centered(frame: Rect, containerRect: Rect)

    /// State 3: Blur Snapshot Proxy (等比例模糊截图代理)
    /// The container is smaller than `minWidth` or `minHeight`, but larger than `iconOnlyThreshold`.
    /// The real window is parked offscreen (with a 1px anchor), and an equal-ratio blurred snapshot is shown.
    case blurSnapshotProxy(
        proxyRect: Rect,
        offscreenRect: Rect,
        targetAspectRatio: Double,
        bestCaptureSize: Size
    )

    /// State 4: Icon-Only Proxy (纯图标毛玻璃代理)
    /// The container drops below `iconOnlyThreshold`.
    /// The real window is parked offscreen, and a frosted glass container with a centered application icon is shown.
    case iconOnlyProxy(
        proxyRect: Rect,
        offscreenRect: Rect
    )

    public var isProxy: Bool {
        switch self {
        case .normal, .centered:
            return false
        case .blurSnapshotProxy, .iconOnlyProxy:
            return true
        }
    }

    public var isNormalOrCentered: Bool {
        !isProxy
    }

    public var targetFrame: Rect {
        switch self {
        case .normal(let frame):
            return frame
        case .centered(let frame, _):
            return frame
        case .blurSnapshotProxy(let proxyRect, _, _, _):
            return proxyRect
        case .iconOnlyProxy(let proxyRect, _):
            return proxyRect
        }
    }

    public var offscreenFrame: Rect? {
        switch self {
        case .normal, .centered:
            return nil
        case .blurSnapshotProxy(_, let offscreenRect, _, _):
            return offscreenRect
        case .iconOnlyProxy(_, let offscreenRect):
            return offscreenRect
        }
    }

    public var description: String {
        switch self {
        case .normal(let frame):
            return "State1.Normal(\(frame))"
        case .centered(let frame, let container):
            return "State2.Centered(win: \(frame), container: \(container))"
        case .blurSnapshotProxy(let proxy, let offscreen, let ratio, let captureSize):
            return "State3.BlurSnapshot(proxy: \(proxy), offscreen: \(offscreen), ratio: \(String(format: "%.2f", ratio)), capSize: \(captureSize))"
        case .iconOnlyProxy(let proxy, let offscreen):
            return "State4.IconOnly(proxy: \(proxy), offscreen: \(offscreen))"
        }
    }
}
