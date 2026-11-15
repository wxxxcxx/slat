import SpoolOS
import SpoolSettings
import AppKit

/// The geometry and visual constants shared by every split-handle window.
///
/// A handle is its own visual and hit bounds: it is not the Gap rectangle. Keeping the arithmetic here makes
/// the zero-gap straddle and the 40% cap testable without creating AppKit windows.
enum SplitHandleMetrics {
    static let thickness: Double = 4.0
    static let maxLength: Double = 48.0
    static let lengthFraction: Double = 0.4
    static let idleAlpha: Double = 0.45
    static let activeAlpha: Double = 1.0

    /// The pill rectangle in engine coordinates, centered on the boundary between two adjacent siblings.
    static func bounds(
        left: Rect,
        right: Rect,
        orientation: SplitOrientation,
        gap: Double
    ) -> Rect {
        switch orientation {
        case .horizontal:
            let boundaryStart = max(left.minY, right.minY)
            let boundaryEnd = min(left.maxY, right.maxY)
            let length = pillLength(for: boundaryEnd - boundaryStart)
            let centerX = left.maxX + (max(0, gap) / 2.0)
            let centerY = (boundaryStart + boundaryEnd) / 2.0
            return Rect(
                x: centerX - (thickness / 2.0),
                y: centerY - (length / 2.0),
                width: thickness,
                height: length
            )
        case .vertical:
            let boundaryStart = max(left.minX, right.minX)
            let boundaryEnd = min(left.maxX, right.maxX)
            let length = pillLength(for: boundaryEnd - boundaryStart)
            let centerX = (boundaryStart + boundaryEnd) / 2.0
            let centerY = left.maxY + (max(0, gap) / 2.0)
            return Rect(
                x: centerX - (length / 2.0),
                y: centerY - (thickness / 2.0),
                width: length,
                height: thickness
            )
        }
    }

    static func alpha(isHovered: Bool, isDragging: Bool) -> Double {
        isHovered || isDragging ? activeAlpha : idleAlpha
    }

    /// Converts absolute screen movement into the split's normalized ratio delta.
    ///
    /// Screen coordinates are mandatory here: the handle window moves under the pointer as the ratio updates,
    /// so deltas from `event.locationInWindow` acquire the window's own motion and visibly oscillate.
    static func ratioDelta(
        from previous: NSPoint,
        to current: NSPoint,
        orientation: SplitOrientation
    ) -> Double {
        if orientation == .horizontal {
            return Double(current.x - previous.x) / 1_000.0
        }
        return Double(-(current.y - previous.y)) / 800.0
    }

    private static func pillLength(for boundaryLength: Double) -> Double {
        min(maxLength, max(0, boundaryLength) * lengthFraction)
    }
}
