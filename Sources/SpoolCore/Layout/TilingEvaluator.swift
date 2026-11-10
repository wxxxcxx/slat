import SpoolKit
import Foundation
import SpoolSettings

/// Evaluates a container and window constraints to determine which of the 4 rendering states applies.
///
/// Implements the decision tree specified in .scratch/layout-core/spec.md §3:
/// - Wc < minWidth || Hc < minHeight -> Proxy Window (State 3 / State 4)
/// - Wc > maxWidth || Hc > maxHeight -> Centered Window (State 2)
/// - Otherwise -> Normal Tiled Window (State 1)
///
/// One refinement over the bare decision tree: when an axis is *fixed size*
/// (`minWidth == maxWidth`, e.g. macOS System Settings at 740x470 with max 740),
/// the window physically cannot shrink, so a container that is only a few points
/// narrower than that fixed size is not "the container cannot accommodate the
/// window". Such a container renders the real window centered at its fixed size
/// (State 2) and the window overhangs the container by at most
/// `fixedSizeShrinkSlack / 2` points per side. Anything narrower than
/// `fixedSize - fixedSizeShrinkSlack` still falls back to the proxy, so a
/// genuinely small container (400 points for a 740-point window) behaves exactly
/// as before. Without this slack the only container width that could leave the
/// proxy state was the fixed size itself, and drag-generated widths (737.2,
/// 742.8, ...) never land on it.
public enum TilingEvaluator {

    /// Absolute per-axis tolerance, in points, granted to *fixed-size* axes
    /// (`minWidth == maxWidth`, respectively `minHeight == maxHeight`).
    ///
    /// A fixed-size window cannot shrink, so a container that is a few points
    /// narrower than the fixed size is only a rounding / drag artifact, not a
    /// window that does not fit. With `fixedSizeShrinkSlack = 8`, a 740-point-wide
    /// System Settings window leaves the proxy state as soon as the container is
    /// at least 732 points wide, and worst-case overhang is 4 points per side.
    /// Containers narrower than `fixedSize - 8` still render the proxy.
    public static let fixedSizeShrinkSlack: Double = 8.0

    /// Sentinel threshold used by AppKit for "no maximum" constraints.
    private static let maxConstraintSentinel: Double = 50000.0

    /// True when an axis is physically fixed (`min == max`) and therefore cannot shrink.
    static func isFixedSizeAxis(min: Double?, max: Double?) -> Bool {
        guard let min, let max, min > 0, max > 0, max < maxConstraintSentinel else { return false }
        return abs(min - max) < 0.5
    }

    /// Tolerance subtracted from `min` before deciding that a container cannot hold the window.
    /// Zero for resizable axes; `fixedSizeShrinkSlack` for fixed-size axes.
    static func shrinkSlack(min: Double?, max: Double?) -> Double {
        isFixedSizeAxis(min: min, max: max) ? fixedSizeShrinkSlack : 0.0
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

        let minW = limits.minWidth ?? 0
        let minH = limits.minHeight ?? 0

        // 1. Check Minimum Constraints: Does the window fit within the container?
        // Fixed-size axes (min == max) get `shrinkSlack` of tolerance, so a container that is
        // only a few points narrower than the fixed size still shows the real window.
        let slackW = shrinkSlack(min: limits.minWidth, max: limits.maxWidth)
        let slackH = shrinkSlack(min: limits.minHeight, max: limits.maxHeight)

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
        let maxW = limits.maxWidth
        let maxH = limits.maxHeight
        let hasValidMaxW = (maxW != nil && maxW! > 0 && maxW! < maxConstraintSentinel)
        let hasValidMaxH = (maxH != nil && maxH! > 0 && maxH! < maxConstraintSentinel)
        let hasMaxW = hasValidMaxW && Wc > maxW!
        let hasMaxH = hasValidMaxH && Hc > maxH!

        // A *fixed-size* axis that only survived the minimum check thanks to `shrinkSlack`
        // (container a few points narrower than minW == maxW) must still be rendered at its
        // fixed size, so it belongs here: centered at the fixed size, overhanging the container
        // by at most `fixedSizeShrinkSlack / 2` points per side. Without this the container
        // would win the width and the app would refuse to shrink, leaving State 1 geometry
        // that does not match the real window.
        let underFixedW = isFixedSizeAxis(min: limits.minWidth, max: limits.maxWidth) && Wc < minW
        let underFixedH = isFixedSizeAxis(min: limits.minHeight, max: limits.maxHeight) && Hc < minH

        if hasMaxW || hasMaxH || underFixedW || underFixedH {
            // State 2: Centered (受限居中)
            let targetW = (hasMaxW || underFixedW) ? maxW! : Wc
            let targetH = (hasMaxH || underFixedH) ? maxH! : Hc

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
