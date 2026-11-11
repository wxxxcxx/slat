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

    /// 窗口所属**应用**是否被隐藏（Cmd+H）。
    ///
    /// 这是应用的状态，不是窗口的状态，但它对引擎的效果与窗口自身的最小化/全屏一样：整个应用被
    /// 隐藏时它的窗口都不在屏幕上，写几何只会让它们下次显示时出现在一个奇怪的位置。
    ///
    /// 它由读数侧填（`WindowEnumerator` 从 `NSRunningApplication` 取），因为核心模块不许直接问系统。
    /// 以前 `SafetyRestorer` 与 `ManagedWindows` 各自去构造 `NSRunningApplication` 问一次，那正是
    /// ADR-0008 要消灭的形状：同一个"窗口现在怎么样"有两个读取入口，测试也就只能靠真实进程。
    public let isHidden: Bool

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
        isFullScreen: Bool,
        /// 应用是否被隐藏。生产的两处读取（`WindowEnumerator.liveWindow(from:)`）必须显式传真值；
        /// 默认值只服务于测试夹具：绝大多数用例不关心 Cmd+H，让它们都写一个 `isHidden: false`
        /// 只会把注意力从被测的事实上挪开。
        isHidden: Bool = false
    ) {
        self.facts = facts
        self.frame = frame
        self.title = title
        self.subrole = subrole
        self.isMovable = isMovable
        self.isResizable = isResizable
        self.isMinimized = isMinimized
        self.isFullScreen = isFullScreen
        self.isHidden = isHidden
    }

    public var description: String {
        let app = appName ?? "PID:\(pid.rawValue)"
        let t = title.map { "\"\($0)\"" } ?? "<untitled>"
        let f = frame.map { "\(Int($0.x)),\(Int($0.y)) \(Int($0.width))x\(Int($0.height))" } ?? "unknown"
        return "LiveWindow(#\(id.rawValue), app: \(app), title: \(t), frame: \(f), layer: \(layer))"
    }
}
