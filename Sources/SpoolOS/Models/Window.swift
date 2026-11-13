import Foundation
import CoreGraphics

/// WindowServer 报告的一个窗口，只带元数据。
///
/// 读写能力已经移走：矩形、标题、子角色、可移动与可缩放、最小化与全屏状态由 `DesktopReading`
/// 读出，移动、缩放、提层、聚焦与最小化由 `WindowWriting` 写入。这里只剩事实，因此全部字段是
/// `let`，没有系统调用，也没有可变的可访问性元素缓存，不再需要 `@unchecked Sendable`。
///
/// 标准窗口过滤发生在能力层内部（见 `WindowEnumerator`），引擎拿到的窗口列表已经过滤过。
public final class Window: Sendable, Identifiable, Hashable, CustomStringConvertible {

    /// Detailed low-level snapshot metadata from WindowServer (if available).
    public struct Snapshot: Equatable, Hashable, Codable, Sendable {
        public let alpha: Double
        public let sharingState: Int
        public let rawLayer: Int

        public init(alpha: Double, sharingState: Int, rawLayer: Int) {
            self.alpha = alpha
            self.sharingState = sharingState
            self.rawLayer = rawLayer
        }
    }

    /// The unique system window identifier.
    public let id: WindowID

    /// The process ID of the application owning this window.
    public let pid: ProcessID

    /// The display name of the owning application (e.g. "Safari", "Terminal").
    public let appName: String?

    /// The window level / layer (e.g. normal, floating, dock, etc.).
    public let layer: WindowLayer

    /// Whether this window is currently rendered on-screen.
    public let isOnScreen: Bool

    /// Optional snapshot metadata from WindowServer.
    public let snapshot: Snapshot?

    /// Bounding rectangle in screen coordinates reported directly by CoreGraphics WindowServer (kCGWindowBounds).
    public let cgBounds: Rect?

    public init(
        id: WindowID,
        pid: ProcessID,
        appName: String? = nil,
        layer: WindowLayer = .normal,
        isOnScreen: Bool = true,
        snapshot: Snapshot? = nil,
        cgBounds: Rect? = nil
    ) {
        self.id = id
        self.pid = pid
        self.appName = appName ?? pid.applicationName
        self.layer = layer
        self.isOnScreen = isOnScreen
        self.snapshot = snapshot
        self.cgBounds = cgBounds
    }

    /// Builds one window fact from a `CGWindowListCopyWindowInfo` entry.
    ///
    /// This is the public adapter from WindowServer's dictionary shape to Spool's
    /// domain model; enumeration and direct conversion use the same initializer.
    public convenience init?(windowServerEntry dict: [CFString: Any]) {
        guard let windowNumber = dict[kCGWindowNumber] as? NSNumber else {
            return nil
        }
        let rawPid = (dict[kCGWindowOwnerPID] as? NSNumber)?.int32Value ?? 0
        let rawLayer = (dict[kCGWindowLayer] as? NSNumber)?.intValue ?? 0
        self.init(
            id: WindowID(windowNumber.uint32Value),
            pid: ProcessID(rawPid),
            appName: dict[kCGWindowOwnerName] as? String,
            layer: WindowLayer(rawLayer: rawLayer),
            isOnScreen: (dict[kCGWindowIsOnscreen] as? NSNumber)?.boolValue ?? false,
            snapshot: Snapshot(
                alpha: (dict[kCGWindowAlpha] as? NSNumber)?.doubleValue ?? 1.0,
                sharingState: (dict[kCGWindowSharingState] as? NSNumber)?.intValue ?? 0,
                rawLayer: rawLayer
            ),
            cgBounds: WindowServerBounds.rect(from: dict[kCGWindowBounds])
        )
    }

    // MARK: - Hashable & Equatable

    public func hash(into hasher: inout Hasher) {
        hasher.combine(id)
    }

    public static func == (lhs: Window, rhs: Window) -> Bool {
        lhs.id == rhs.id
    }

    public var description: String {
        let app = appName ?? "PID:\(pid.rawValue)"
        let f = cgBounds.map { "CG:\(Int($0.x)),\(Int($0.y)) \(Int($0.width))x\(Int($0.height))" } ?? "unknown"
        return "Window(#\(id.rawValue), app: \(app), frame: \(f), layer: \(layer))"
    }
}
