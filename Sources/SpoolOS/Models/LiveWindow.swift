import Foundation

/// 一个活窗口的当前状态：`Window` 带 WindowServer 元数据，这个类型补上需要向可访问性系统读取的部分。
///
/// 为什么不叫 `WindowFacts`：那个名字已经属于分类器刻意只有三字段的纯值类型（层号、是否在屏、
/// 子角色），把更多字段塞进去会毁掉它"不需要真实窗口就能测"的性质。`liveWindow` 这个说法在
/// 引擎里已经用了很久，含义一致。
///
/// 它是读数 port 的返回值，不是可写对象：没有任何方法，也没有 AX 元素缓存。谁要移动或聚焦窗口，
/// 经 `WindowWriting` 表达。
public struct LiveWindow: Identifiable, Equatable, Sendable, CustomStringConvertible {

    /// WindowServer 元数据。与 `Window` 一样是纯事实。
    public let facts: Window

    /// 可访问性报告的当前矩形；窗口读不到时为 `nil`。
    public let frame: Rect?

    /// 窗口标题，读不到时为 `nil`。
    public let title: String?

    /// 可访问性子角色（如 `"AXStandardWindow"`、`"AXDialog"`）。
    public let subrole: String?

    /// 窗口是否接受位置写入。
    public let isMovable: Bool

    /// 窗口是否接受尺寸写入。
    public let isResizable: Bool

    /// 窗口是否已最小化到 Dock。
    public let isMinimized: Bool

    /// 窗口是否处于 macOS 原生全屏。
    public let isFullScreen: Bool

    public var id: WindowID { facts.id }
    public var pid: ProcessID { facts.pid }
    public var appName: String? { facts.appName }
    public var layer: WindowLayer { facts.layer }
    public var isOnScreen: Bool { facts.isOnScreen }
    public var snapshot: Window.Snapshot? { facts.snapshot }
    public var cgBounds: Rect? { facts.cgBounds }

    public init(
        facts: Window,
        frame: Rect?,
        title: String?,
        subrole: String?,
        isMovable: Bool,
        isResizable: Bool,
        isMinimized: Bool,
        isFullScreen: Bool
    ) {
        self.facts = facts
        self.frame = frame
        self.title = title
        self.subrole = subrole
        self.isMovable = isMovable
        self.isResizable = isResizable
        self.isMinimized = isMinimized
        self.isFullScreen = isFullScreen
    }

    public var description: String {
        let app = appName ?? "PID:\(pid.rawValue)"
        let t = title.map { "\"\($0)\"" } ?? "<untitled>"
        let f = frame.map { "\(Int($0.x)),\(Int($0.y)) \(Int($0.width))x\(Int($0.height))" } ?? "unknown"
        return "LiveWindow(#\(id.rawValue), app: \(app), title: \(t), frame: \(f), layer: \(layer))"
    }
}
