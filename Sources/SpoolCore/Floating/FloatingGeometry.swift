import SpoolOS
import Foundation

/// What actually happened to a geometry request.
///
/// macOS answers `AXUIElementSetAttributeValue` with success even when the window
/// does not move, and can honour one axis while silently clamping the other. The
/// only dependable evidence is reading the geometry back, which is why the verdict
/// is a value computed from (before, requested, observed) rather than a Bool.
///
/// Spec: `.scratch/floating-layer/spec.md` §4.
public enum GeometryOutcome: Equatable, Sendable, CustomStringConvertible {
    /// The window is exactly where / how big it was asked to be.
    case applied

    /// The window moved or resized, but not to the requested value. The reported
    /// value is what it settled on, and the next increment must build on it.
    case clamped(actual: Rect)

    /// Nothing changed at all: the write was accepted and ignored.
    case refused

    public var description: String {
        switch self {
        case .applied: return "applied"
        case .clamped(let actual): return "clamped(\(actual))"
        case .refused: return "refused"
        }
    }
}

/// Geometry arithmetic for floating windows.
///
/// Everything here is pure so it can be tested without touching a window: the
/// decision "did the write take effect" is the part that is easy to get wrong and
/// hard to observe, so it is kept out of the Accessibility call.
///
/// Spec: `.scratch/floating-layer/spec.md` §4.
public enum FloatingGeometry {

    /// Pixels moved per key press on the relevant axis.
    public static let moveStep: Double = 20

    /// Pixels added or removed from a dimension per key press.
    public static let resizeStep: Double = 20

    /// How long to keep polling for the geometry to settle.
    ///
    /// Measured settle time is 50–55ms, so a single read immediately after the
    /// write sees the old value and would report a false refusal.
    public static let settleTimeout: TimeInterval = 0.25

    /// Interval between read-backs while waiting for the geometry to settle.
    public static let settlePollInterval: TimeInterval = 0.02

    // MARK: - Target computation

    /// The rectangle a move command asks for.
    ///
    /// Coordinates are the AX screen space: origin top-left, x growing right,
    /// y growing down, matching `AGENTS.md` §3.3.
    public static func moveTarget(
        from current: Rect,
        direction: Direction
    ) -> Rect {
        var target = current
        switch direction {
        case .left: target.origin.x -= moveStep
        case .right: target.origin.x += moveStep
        case .up: target.origin.y -= moveStep
        case .down: target.origin.y += moveStep
        }
        return target
    }

    /// The rectangle a resize command asks for.
    ///
    /// Growing to the right / down adds to the far edge; growing to the left / up
    /// moves the origin so the opposite edge stays put.
    public static func resizeTarget(
        from current: Rect,
        direction: Direction
    ) -> Rect {
        var target = current
        switch direction {
        case .right:
            target.size.width += resizeStep
        case .left:
            target.size.width -= resizeStep
            target.origin.x += resizeStep
        case .down:
            target.size.height += resizeStep
        case .up:
            target.size.height -= resizeStep
            target.origin.y += resizeStep
        }
        return target
    }

    // MARK: - Outcome

    /// Judges a geometry write from the readings around it.
    ///
    /// - Parameters:
    ///   - before: Geometry read immediately before the write.
    ///   - requested: The geometry the write asked for.
    ///   - observed: Geometry read after the settle window elapsed.
    /// - Returns: What the platform actually did.
    public static func outcome(
        before: Rect,
        requested: Rect,
        observed: Rect
    ) -> GeometryOutcome {
        if rectsEqual(observed, requested) {
            return .applied
        }
        if rectsEqual(observed, before) {
            return .refused
        }
        return .clamped(actual: observed)
    }

    /// Equality with the tolerance Windows applies to reported geometry.
    ///
    /// Anything under a pixel is noise; anything at or above it is a real
    /// difference the caller must react to.
    ///
    /// 刻意不复用 `WindowWriteTolerance`：那一组常量答的是另一个问题（"这次写入到位没有"，
    /// `<=` 且尺寸用 2 点，按写入侧的一次读回校准过）。这里答的是"两帧几何观察是否相同"，
    /// 平面处理原点与尺寸、用的是严格 `<`，把两者合并会让其中一边的语义被另一边悄悄改掉。
    public static func rectsEqual(_ lhs: Rect, _ rhs: Rect) -> Bool {
        let tolerance = 1.0
        return abs(lhs.origin.x - rhs.origin.x) < tolerance
            && abs(lhs.origin.y - rhs.origin.y) < tolerance
            && abs(lhs.size.width - rhs.size.width) < tolerance
            && abs(lhs.size.height - rhs.size.height) < tolerance
    }
}
