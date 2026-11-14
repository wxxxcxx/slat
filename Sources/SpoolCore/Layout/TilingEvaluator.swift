import SpoolOS
import Foundation
import SpoolSettings

/// Evaluates a container and window constraints to determine which of the 4 rendering states applies.
///
/// Implements the decision tree specified in .scratch/layout-core/spec.md §3:
/// - Wc < minWidth || Hc < minHeight -> Proxy Window (State 3 / State 4)
/// - Wc > maxWidth || Hc > maxHeight -> Centered Window (State 2)
/// - Otherwise -> Normal Tiled Window (State 1)
///
/// One refinement over the bare decision tree: when a container is only a few
/// points narrower than the window's minimum on an axis, the real window is
/// centered at that minimum and overhangs by at most `minimumSizeShrinkSlack / 2`
/// points per side. This applies to fixed-size axes and to resizable windows:
/// the app cannot shrink below its declared minimum either way. Anything narrower
/// than `minimum - minimumSizeShrinkSlack` still falls back to the proxy, so a
/// genuinely small container (300 points for a 360-point window) behaves as before.
public enum TilingEvaluator {

    /// Absolute per-axis tolerance, in points, between a container and the window minimum.
    ///
    /// A window cannot shrink below its declared minimum, so a container only a few
    /// points narrower is a rounding / drag artifact rather than a window that does
    /// not fit. With `minimumSizeShrinkSlack = 8`, a 360-point-wide Zed window leaves
    /// the proxy state as soon as its container is at least 352 points wide, and the
    /// worst-case overhang is 4 points per side. Containers below `minimum - 8`
    /// still render the proxy.
    public static let minimumSizeShrinkSlack: Double = 8.0

    /// Sentinel threshold used by AppKit for "no maximum" constraints.
    private static let maxConstraintSentinel: Double = 50000.0

    /// True when an axis is physically fixed (`min == max`) and therefore cannot shrink.
    static func isFixedSizeAxis(min: Double?, max: Double?) -> Bool {
        guard let min, let max, min > 0, max > 0, max < maxConstraintSentinel else { return false }
        return abs(min - max) < 0.5
    }

    /// Tolerance subtracted from a declared minimum before deciding that a container cannot
    /// hold the real window.
    static func shrinkSlack(min: Double?) -> Double {
        guard let min, min > 0 else { return 0 }
        return minimumSizeShrinkSlack
    }

    /// Evaluates the target rendering state for a window given its container rectangle and size limits.
    ///
    /// - Parameters:
    ///   - limits: Window size limits (minWidth, minHeight, maxWidth, maxHeight).
    ///   - containerRect: The geometry allocated to this container by the ContainerTree.
    ///   - screenBounds: The bounding box of the display (to calculate offscreen parking anchors).
    ///   - config: Layout configuration.
    /// - Returns: The computed `WindowTileState`.
    public static func evaluate(
        limits: WindowLimits,
        containerRect: Rect,
        screenBounds: Rect,
        config: LayoutConfig = .default
    ) -> WindowTileState {
        let Wc = containerRect.width
        let Hc = containerRect.height

        let minW = limits.minWidth.finiteValue ?? 0
        let minH = limits.minHeight.finiteValue ?? 0

        // 1. Check Minimum Constraints: Does the window fit within the container?
        // Every declared minimum gets a small tolerance, so a container that is only a few
        // points narrower than the app's hard minimum still shows the real window.
        let slackW = shrinkSlack(min: limits.minWidth.finiteValue)
        let slackH = shrinkSlack(min: limits.minHeight.finiteValue)

        let exceedsMinW = minW > 0 && Wc < minW - slackW
        let exceedsMinH = minH > 0 && Hc < minH - slackH
        if exceedsMinW || exceedsMinH {
            // Container cannot accommodate the window's physical minimum dimensions!
            // Calculate aspect ratio and offscreen parking coordinates
            let targetRatio = Hc > 0 ? (Wc / Hc) : 1.0

            let baseMinW = max(minW, 50.0)
            let baseMinH = max(minH, 50.0)

            // Calculate optimum offscreen capture dimensions matching the container's aspect ratio
            let capW = max(baseMinW, baseMinH * targetRatio)
            let capH = max(baseMinH, baseMinW / targetRatio)
            let bestCaptureSize = Size(width: capW, height: capH)

            let offscreenRect = calculateOffscreenRect(
                windowSize: bestCaptureSize,
                screenBounds: screenBounds,
                corner: config.offscreenCorner
            )

            // Check if container is too tiny for live screenshot rendering
            if Wc < config.iconOnlyThreshold.width || Hc < config.iconOnlyThreshold.height {
                // State 4: Icon-Only Proxy
                return .iconOnlyProxy(
                    proxyRect: containerRect,
                    offscreenRect: offscreenRect
                )
            } else {
                // State 3: Blur Snapshot Proxy
                return .blurSnapshotProxy(
                    proxyRect: containerRect,
                    offscreenRect: offscreenRect,
                    targetAspectRatio: targetRatio,
                    bestCaptureSize: bestCaptureSize
                )
            }
        }

        // 2. Check Maximum Constraints: Does the container exceed window's maximum dimensions?
        let maxW = limits.maxWidth.finiteValue
        let maxH = limits.maxHeight.finiteValue
        let hasValidMaxW = maxW.map { $0 > 0 && $0 < maxConstraintSentinel } ?? false
        let hasValidMaxH = maxH.map { $0 > 0 && $0 < maxConstraintSentinel } ?? false
        let hasMaxW = hasValidMaxW && Wc > (maxW ?? 0)
        let hasMaxH = hasValidMaxH && Hc > (maxH ?? 0)

        // An axis that only survived the minimum check thanks to `shrinkSlack` must still be
        // rendered at the window's hard minimum, not the smaller container. The app would
        // otherwise refuse the container-sized write and leave State 1 geometry that does not
        // match the real window.
        let underMinW = minW > 0 && Wc < minW
        let underMinH = minH > 0 && Hc < minH

        if hasMaxW || hasMaxH || underMinW || underMinH {
            // State 2: Centered (受限居中)
            let targetW: Double
            if hasMaxW, let maxW {
                targetW = maxW
            } else if underMinW {
                targetW = minW
            } else {
                targetW = Wc
            }

            let targetH: Double
            if hasMaxH, let maxH {
                targetH = maxH
            } else if underMinH {
                targetH = minH
            } else {
                targetH = Hc
            }

            let targetX = containerRect.x + (Wc - targetW) / 2.0
            let targetY = containerRect.y + (Hc - targetH) / 2.0

            let centeredFrame = Rect(
                x: targetX,
                y: targetY,
                width: targetW,
                height: targetH
            )

            return .centered(
                frame: centeredFrame,
                containerRect: containerRect
            )
        }

        // 3. State 1: Normal (完美平铺)
        return .normal(frame: containerRect)
    }

    /// Calculates the offscreen parking frame for a real window retaining a 1px anchor on screen.
    public static func calculateOffscreenRect(
        windowSize: Size,
        screenBounds: Rect,
        corner: OffscreenCorner
    ) -> Rect {
        let windowWidth = windowSize.width
        let windowHeight = windowSize.height

        switch corner {
        case .bottomRight:
            // Sits at bottom-right outside screen, leaving 1px inside screen bounds
            return Rect(
                x: screenBounds.maxX - 1.0,
                y: screenBounds.maxY - 1.0,
                width: windowWidth,
                height: windowHeight
            )

        case .bottomLeft:
            return Rect(
                x: screenBounds.minX - windowWidth + 1.0,
                y: screenBounds.maxY - 1.0,
                width: windowWidth,
                height: windowHeight
            )

        case .right:
            return Rect(
                x: screenBounds.maxX - 1.0,
                y: screenBounds.midY - (windowHeight / 2.0),
                width: windowWidth,
                height: windowHeight
            )

        case .left:
            return Rect(
                x: screenBounds.minX - windowWidth + 1.0,
                y: screenBounds.midY - (windowHeight / 2.0),
                width: windowWidth,
                height: windowHeight
            )
        }
    }
}
