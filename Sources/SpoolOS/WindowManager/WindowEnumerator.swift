import SpoolSettings
import Foundation
import ApplicationServices
import CoreGraphics
import AppKit

/// Options for filtering and querying system windows.
public struct WindowFilterOptions: Sendable {
    /// Only include windows currently drawn on screen.
    public var onScreenOnly: Bool

    /// Only include standard application windows (normal layer, non-dock, non-menubar).
    public var standardWindowsOnly: Bool

    /// Minimum window dimensions to filter out zero-sized/hidden helper windows.
    public var minimumSize: Size?

    /// When `true`, filters out windows belonging to the current process. Defaults to `true`.
    public var excludesOwnProcessWindows: Bool

    public init(
        onScreenOnly: Bool = true,
        standardWindowsOnly: Bool = true,
        minimumSize: Size? = Size(width: 50, height: 50),
        excludesOwnProcessWindows: Bool = true
    ) {
        self.onScreenOnly = onScreenOnly
        self.standardWindowsOnly = standardWindowsOnly
        self.minimumSize = minimumSize
        self.excludesOwnProcessWindows = excludesOwnProcessWindows
    }

    public static let all = WindowFilterOptions(onScreenOnly: false, standardWindowsOnly: false, minimumSize: nil)
    public static let standardVisible = WindowFilterOptions(onScreenOnly: true, standardWindowsOnly: true, minimumSize: Size(width: 50, height: 50))

    /// On-screen windows **without** the standard-window restriction.
    ///
    /// This is what the floating layer needs: `standardVisible` drops every window
    /// whose subrole is not `AXStandardWindow`, so dialogs and panels never reach
    /// the coordinator at all. The 50x50 floor stays, because it is what filters
    /// out zero-sized helper surfaces; `standardWindowsOnly: false` is the only
    /// difference from `standardVisible`.
    ///
    /// Spec: `.scratch/floating-layer/spec.md` §7.2.
    public static let onScreenAnyWindow = WindowFilterOptions(
        onScreenOnly: true,
        standardWindowsOnly: false,
        minimumSize: Size(width: 50, height: 50)
    )

    /// Standard windows **wherever they are**, on screen or not.
    ///
    /// 这一档只有复原流程需要，因为它的判据是"这个窗口现在在屏外"：`onScreenOnly` 会在那条判据
    /// 之前就把候选删掉，而 `kCGWindowIsOnscreen` 为假的窗口恰恰是要找的那批。真机上确实有窗口停在
    /// 正常位置却报 `onscreen=false`（Zed `#14183`，`1880x495 at (20,51)`），所以这不是理论边界。
    ///
    /// 两个"不"是刻意的，都是为了让它在**退出流程里**能用：
    ///
    /// - 不做 `standardWindowsOnly`：那会为全机每一个窗口做一次 `AXWindows` 往返。真机上实测
    ///   （`sample` 抓到的调用栈）这一步能把 `spool quit` 卡在 `AXUIElementCopyAttributeValue`
    ///   里几十秒——退出流程不许有一次全机 AX 扫描。"标准"由调用方在留下来的少数候选上判：
    ///   先按 `layer == .normal` 免费筛一遍，只为真的屏外的那些读一次活窗口。
    /// - 保留 50×50 的尺寸下限（读 `cgBounds`，不碰 AX）：它挡掉零尺寸的辅助面。
    ///
    /// 真机实测这条路径在 978 个窗口的机器上的代价：枚举加层/几何筛选 50.6ms，屏外候选 5 个，
    /// 每个候选一次 `AXWindows` 往返共 120.7ms，合计 171.2ms（`/tmp/t10probe/rostercost`）。
    /// 相比之下 `standardWindowsOnly` 要对 978 个窗口各做一次往返——那才是 `spool quit` 卡住的形态。
    public static let anywhereAnyWindow = WindowFilterOptions(
        onScreenOnly: false,
        standardWindowsOnly: false,
        minimumSize: Size(width: 50, height: 50)
    )
}

/// Provides window enumeration APIs returning unified `Window` facts.
///
/// Reading a window's live state (frame, title, subrole, limits, …) is `DesktopReading`'s job.
/// This type only lists WindowServer metadata and performs the capability-layer filtering that
/// needs an Accessibility probe.
enum WindowEnumerator {

    // MARK: - Minimum Size Filtering

    /// The size a window should be judged by: the WindowServer's own bounds when it has them,
    /// the Accessibility frame only when it does not.
    ///
    /// `kCGWindowBounds` is already in the dictionary `makeWindow` receives, so preferring it
    /// costs nothing and works for the windows Accessibility cannot resolve at all. The
    /// Accessibility frame stays as the fallback for the one case CoreGraphics has no bounds
    /// for a window it just listed, which no measurement on this machine has produced.
    static func filterSize(cgBounds: Rect?, axFrame: Rect?) -> Size? {
        if let cgBounds { return cgBounds.size }
        if let axFrame { return axFrame.size }
        return nil
    }

    /// Evaluates whether a candidate size satisfies the minimum size constraint.
    ///
    /// Unknown sizes (`nil`) fail the check: the safe default for unmeasurable surfaces is to exclude them.
    static func passesMinimumSize(_ size: Size?, minimum: Size) -> Bool {
        guard let size else { return false }
        return size.width >= minimum.width && size.height >= minimum.height
    }

    /// Backwards-compatible overload for callers passing `(size: Size?, minimum: Size)`.
    internal static func passesMinimumSize(size: Size?, minimum: Size) -> Bool {
        passesMinimumSize(size, minimum: minimum)
    }

    /// Determines whether a window satisfies the minimum size requirement of the filter.
    internal static func passesMinimumSize(window: Window, axFrame: Rect? = nil, minimum: Size) -> Bool {
        passesMinimumSize(filterSize(cgBounds: window.cgBounds, axFrame: axFrame), minimum: minimum)
    }

    /// Whether a window is a standard interactive user window.
    ///
    /// The Accessibility subrole decides when it is readable. When it is not, the layer alone decides:
    /// 子角色与 AX 矩形来自同一次 `AXWindows` 查询，`resolveAXElement` 返回 nil 就两者都是 nil，
    /// 所以"读不到子角色"必然也"读不到 AX 尺寸"。旧退回分支要求 AX 尺寸 > 50，于是"读不到"被当成
    /// "尺寸不合格"，窗口必然被丢——启动后树为空正是这条分支的结果。
    ///
    /// 尺寸这道过滤并没有消失，只是搬到了它该在的地方：`.standardVisible` 的 `minimumSize` 读
    /// `cgBounds`（WindowServer 自己的事实，不依赖 AX），所以收窄的仍是真正太小的窗口，而不是
    /// 我们暂时看不见的窗口。
    static func isStandardWindow(_ window: Window, axSubrole: String?) -> Bool {
        if let axSubrole {
            return axSubrole == (kAXStandardWindowSubrole as String)
        }
        return window.layer == .normal
    }

    /// The process doing the enumerating: its own windows are never candidates.
    private static let ownProcessID = ProcessID(ProcessInfo.processInfo.processIdentifier)

    /// Runs one window through the filter, returning `nil` when it is dropped.
    ///
    /// `axElement` is an autoclosure so the Accessibility probe runs only when the filter
    /// actually needs it: the `.all` preset never asks for a subrole or an AX frame.
    ///
    /// Internal rather than private so tests can verify filter behavior on constructed `Window`
    /// instances without a real window.
    static func filtered(
        _ window: Window,
        filter: WindowFilterOptions,
        axElement: @autoclosure () -> AXUIElement? = nil
    ) -> Window? {
        if filter.onScreenOnly && !window.isOnScreen {
            return nil
        }
        if filter.excludesOwnProcessWindows && window.pid == ownProcessID {
            return nil
        }

        let element: AXUIElement?
        if filter.standardWindowsOnly || (filter.minimumSize != nil && window.cgBounds == nil) {
            element = axElement()
        } else {
            element = nil
        }

        if filter.standardWindowsOnly {
            let subrole = element.flatMap {
                AccessibilityBridge.getStringAttribute(kAXSubroleAttribute as CFString, from: $0)
            }
            if !isStandardWindow(window, axSubrole: subrole) {
                return nil
            }
        }

        if let minSize = filter.minimumSize {
            let axFrame = window.cgBounds == nil ? element.flatMap(Self.frame(of:)) : nil
            if !passesMinimumSize(filterSize(cgBounds: window.cgBounds, axFrame: axFrame), minimum: minSize) {
                return nil
            }
        }
        return window
    }

    /// 返回一个引擎坐标点下窗口 ID 的从前到后顺序。
    ///
    /// `.optionAll` 保留完整的 WindowServer 层序，包括屏外与 Spool 自己的窗口。能力层不替引擎
    /// 判断成员资格：覆盖层、替身、浮动窗口是否该被排除，只有拿到当前 `Container Tree` 的调用方知道。
    static func windowIDs(at point: Point) -> [WindowID] {
        guard let infoList = CGWindowListCopyWindowInfo([.optionAll], kCGNullWindowID) as? [[CFString: Any]] else {
            return []
        }
        return windowIDs(at: point, from: infoList)
    }

    /// 纯解码入口：相同的 WindowServer 字典既可用于枚举，也可按点读层序。
    static func windowIDs(at point: Point, from infoList: [[CFString: Any]]) -> [WindowID] {
        infoList.compactMap { dict in
            guard let number = dict[kCGWindowNumber] as? NSNumber,
                  let bounds = WindowServerBounds.rect(from: dict[kCGWindowBounds]),
                  bounds.width > 0,
                  bounds.height > 0,
                  bounds.contains(point) else {
                return nil
            }
            return WindowID(number.uint32Value)
        }
    }

    /// Enumerates all windows matching the provided filter criteria.
    /// - Parameter filter: Window filtering criteria.
    /// - Returns: An array of unified `Window` facts.
    static func enumerateWindows(
        filter: WindowFilterOptions = .all
    ) -> [Window] {
        guard let infoList = CGWindowListCopyWindowInfo([.optionAll], kCGNullWindowID) as? [[CFString: Any]] else {
            return []
        }

        return infoList.compactMap { dict in
            guard let window = makeWindow(from: dict) else { return nil }
            return filtered(window, filter: filter, axElement: resolveAXElement(for: window))
        }
    }

    /// Convenience method to enumerate all standard, visible, interactive user windows.
    public static func enumerateVisibleWindows() -> [Window] {
        guard let infoList = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[CFString: Any]] else {
            return []
        }

        let filter = WindowFilterOptions.standardVisible
        return infoList.compactMap { dict in
            guard let window = makeWindow(from: dict) else { return nil }
            return filtered(window, filter: filter, axElement: resolveAXElement(for: window))
        }
    }

    /// Convenience method to enumerate on-screen windows of any subrole.
    ///
    /// Mirrors `enumerateVisibleWindows()` but keeps non-standard windows, which is
    /// what the floating layer needs to see dialogs at all.
    ///
    /// Spec: `.scratch/floating-layer/spec.md` §7.2.
    public static func enumerateOnScreenWindows() -> [Window] {
        guard let infoList = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[CFString: Any]] else {
            return []
        }

        let filter = WindowFilterOptions.onScreenAnyWindow
        return infoList.compactMap { dict in
            guard let window = makeWindow(from: dict) else { return nil }
            return filtered(window, filter: filter, axElement: resolveAXElement(for: window))
        }
    }

    // MARK: - Live state

    /// Retrieves the window that currently has keyboard and user focus.
    public static func focusedWindow() -> LiveWindow? {
        let systemWide = AXUIElementCreateSystemWide()
        var focusedAppValue: AnyObject?
        let appResult = AXUIElementCopyAttributeValue(systemWide, kAXFocusedApplicationAttribute as CFString, &focusedAppValue)
        guard appResult == .success, let focusedApp = focusedAppValue else {
            return nil
        }
        let appElement = focusedApp as! AXUIElement

        var focusedWindowValue: AnyObject?
        let winResult = AXUIElementCopyAttributeValue(appElement, kAXFocusedWindowAttribute as CFString, &focusedWindowValue)
        guard winResult == .success, let focusedWin = focusedWindowValue else {
            return nil
        }
        let winElement = focusedWin as! AXUIElement

        var rawPid: pid_t = 0
        AXUIElementGetPid(winElement, &rawPid)
        let pid = ProcessID(rawPid)

        guard let wid = AccessibilityBridge.getWindowID(from: winElement) else {
            return nil
        }

        let facts = Window(
            id: WindowID(wid),
            pid: pid,
            layer: .normal,
            isOnScreen: true,
            snapshot: nil,
            cgBounds: nil
        )
        return liveWindow(from: facts, axElement: winElement)
    }

    /// 应用是否被隐藏（Cmd+H）。
    ///
    /// 唯一的取值点是 AppKit：`NSRunningApplication` 属于能力层，读窗口事实的路径经它取真值，核心
    /// 模块只读 `LiveWindow.isHidden`（ADR-0008）。
    ///
    /// 代价是每个窗口一次 `NSRunningApplication` 查询：它仍是一次进程内查询，但会为 pid 建一个
    /// 对象并问 LaunchServices 要应用记录。布局每趟每窗口都会读一次 `LiveWindow`，所以它被放在
    /// 构造活窗口这一处、随其它字段一起取出，而不是让调用方各问一次——那样同一个进程的窗口会被
    /// 问 N 次，且每个调用点都要 import AppKit。
    private static func appIsHidden(pid: ProcessID) -> Bool {
        NSRunningApplication(processIdentifier: pid.rawValue)?.isHidden ?? false
    }

    /// Builds the live state for a WindowServer fact, resolving its AX element when not supplied.
    static func liveWindow(from window: Window, axElement: AXUIElement? = nil) -> LiveWindow {
        // 应用隐藏状态与 AX 元素无关：读不到 AX 的窗口同样要知道它的应用是不是被 Cmd+H 藏了。
        let isHidden = appIsHidden(pid: window.pid)
        let element = axElement ?? resolveAXElement(for: window)
        guard let element else {
            return LiveWindow(
                facts: window,
                frame: nil,
                title: nil,
                subrole: nil,
                isMovable: false,
                isResizable: true,
                isMinimized: false,
                isFullScreen: false,
                isHidden: isHidden
            )
        }

        let title = AccessibilityBridge
            .getStringAttribute(kAXTitleAttribute as CFString, from: element)
            .flatMap { $0.isEmpty ? nil : $0 }

        return LiveWindow(
            facts: window,
            frame: frame(of: element),
            title: title,
            subrole: AccessibilityBridge.getStringAttribute(kAXSubroleAttribute as CFString, from: element),
            isMovable: AccessibilityBridge.isSettable(kAXPositionAttribute as CFString, on: element),
            isResizable: AccessibilityBridge.isSettable(kAXSizeAttribute as CFString, on: element),
            isMinimized: AccessibilityBridge.getBoolAttribute(kAXMinimizedAttribute as CFString, from: element) ?? false,
            isFullScreen: AccessibilityBridge.getBoolAttribute("AXFullScreen" as CFString, from: element) ?? false,
            isHidden: isHidden
        )
    }

    /// Finds the window facts matching the specified `WindowID`.
    public static func findWindow(by id: WindowID) -> Window? {
        enumerateWindows().first { $0.id == id }
    }

    /// Finds the live state of the window matching the specified `WindowID`.
    public static func findLiveWindow(by id: WindowID) -> LiveWindow? {
        guard let facts = findWindow(by: id) else { return nil }
        return liveWindow(from: facts)
    }

    // MARK: - Accessibility resolution

    /// Resolves the AX element for a window by asking its application for its window list.
    ///
    /// The mutable cache that used to live on `Window` is gone; resolving is now the caller's
    /// business, and the value types that cross the capability boundary never hold an element.
    static func resolveAXElement(for window: Window) -> AXUIElement? {
        let appElement = AXUIElementCreateApplication(window.pid.rawValue)
        let elements = AccessibilityBridge.getElementsAttribute(kAXWindowsAttribute as CFString, from: appElement)
        for element in elements {
            if let wid = AccessibilityBridge.getWindowID(from: element), wid == window.id.rawValue {
                return element
            }
        }
        return nil
    }

    /// Resolves a window's AX element from its identifier alone.
    ///
    /// Used by the write port, whose whole input is an identifier: the identifier is what the tree
    /// holds, and the facts behind it are re-read rather than cached across calls.
    static func resolveAXElement(forWindowID id: WindowID) -> AXUIElement? {
        guard let facts = findWindow(by: id) else { return nil }
        return resolveAXElement(for: facts)
    }

    /// Reads an AX element's frame from its position and size attributes.
    static func frame(of element: AXUIElement) -> Rect? {
        guard let position = AccessibilityBridge.getPointAttribute(kAXPositionAttribute as CFString, from: element),
              let size = AccessibilityBridge.getSizeAttribute(kAXSizeAttribute as CFString, from: element) else {
            return nil
        }
        return Rect(origin: Point(position), size: Size(size))
    }

    // MARK: - Window Creation Helper

    /// Builds one `Window` from a `CGWindowListCopyWindowInfo` entry.
    ///
    /// Internal rather than private so the filter can be tested against a real
    /// window-list dictionary without a real window.
    static func makeWindow(from dict: [CFString: Any]) -> Window? {
        guard let windowNumber = dict[kCGWindowNumber] as? NSNumber else {
            return nil
        }
        let windowID = WindowID(windowNumber.uint32Value)
        let rawPid = (dict[kCGWindowOwnerPID] as? NSNumber)?.int32Value ?? 0
        let pid = ProcessID(rawPid)
        let ownerName = dict[kCGWindowOwnerName] as? String
        let rawLayer = (dict[kCGWindowLayer] as? NSNumber)?.intValue ?? 0
        let layer = WindowLayer(rawLayer: rawLayer)
        let alpha = (dict[kCGWindowAlpha] as? NSNumber)?.doubleValue ?? 1.0
        let isOnScreen = (dict[kCGWindowIsOnscreen] as? NSNumber)?.boolValue ?? false
        let sharingState = (dict[kCGWindowSharingState] as? NSNumber)?.intValue ?? 0

        let snapshot = Window.Snapshot(
            alpha: alpha,
            sharingState: sharingState,
            rawLayer: rawLayer
        )

        let cgBounds = WindowServerBounds.rect(from: dict[kCGWindowBounds])

        return Window(
            id: windowID,
            pid: pid,
            appName: ownerName,
            layer: layer,
            isOnScreen: isOnScreen,
            snapshot: snapshot,
            cgBounds: cgBounds
        )
    }
}
