import SpoolKit
import Foundation

/// Evaluates a container and window constraints to determine which of the 4 rendering states applies.
///
/// Implements the decision tree specified in DESIGN_SPEC.md §3:
/// - Wc < minWidth || Hc < minHeight -> Proxy Window (State 3 / State 4)
/// - Wc > maxWidth || Hc > maxHeight -> Centered Window (State 2)
/// - Otherwise -> Normal Tiled Window (State 1)
public enum TilingEvaluator {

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
        let exceedsMinW = minW > 0 && Wc < minW
        let exceedsMinH = minH > 0 && Hc < minH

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
        let hasMaxW = (maxW != nil && maxW! > 0 && maxW! < 50000 && Wc > maxW!)
        let hasMaxH = (maxH != nil && maxH! > 0 && maxH! < 50000 && Hc > maxH!)

        if hasMaxW || hasMaxH {
            // State 2: Centered (受限居中)
            let targetW = hasMaxW ? maxW! : Wc
            let targetH = hasMaxH ? maxH! : Hc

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
        let w = windowSize.width
        let h = windowSize.height

        switch corner {
        case .bottomRight:
            // Sits at bottom-right outside screen, leaving 1px inside screen bounds
            return Rect(
                x: screenBounds.maxX - 1.0,
                y: screenBounds.maxY - 1.0,
                width: w,
                height: h
            )

        case .bottomLeft:
            return Rect(
                x: screenBounds.minX - w + 1.0,
                y: screenBounds.maxY - 1.0,
                width: w,
                height: h
            )

        case .right:
            return Rect(
                x: screenBounds.maxX - 1.0,
                y: screenBounds.midY - (h / 2.0),
                width: w,
                height: h
            )

        case .left:
            return Rect(
                x: screenBounds.minX - w + 1.0,
                y: screenBounds.midY - (h / 2.0),
                width: w,
                height: h
            )
        }
    }
}
