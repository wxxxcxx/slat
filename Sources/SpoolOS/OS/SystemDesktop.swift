import Foundation
import ApplicationServices
import AppKit

/// 读数 port 的生产实现。
///
/// 它是引擎之外唯一能读可访问性的地方，所以标准窗口过滤也必须在这里完成：引擎拿到的列表已经过滤过。
/// 显示器与 Space 的读数在 ticket 03 落地；本阶段返回空值，但签名与值类型已经定型。
public struct SystemDesktop: DesktopReading, Sendable {

    private let windowServerAccess: WindowServerAccess

    public init() {
        self.windowServerAccess = .production
    }

    init(windowServerAccess: WindowServerAccess) {
        self.windowServerAccess = windowServerAccess
    }

    // MARK: - Windows

    public func windows(filter: WindowFilterOptions, on display: DisplayID?) -> [Window] {
        let windows = WindowEnumerator.enumerateWindows(filter: filter)
        guard let display else { return windows }
        let ownership = displays(ofWindows: windows.map(\.id))
        return windows.filter { ownership[$0.id] == display }
    }

    public func window(_ windowID: WindowID) -> LiveWindow? {
        guard let facts = WindowEnumerator.findWindow(by: windowID) else { return nil }

        let privateFrame: Rect?
        switch windowServerAccess.readFrame(for: windowID, knownBounds: facts.cgBounds) {
        case .frame(let frame):
            privateFrame = frame
        case .missing, .unavailable, .rejected:
            privateFrame = nil
        }

        // The WindowServer frame is only an optimization. AX/CG remain the correctness fallback,
        // and the other LiveWindow facts still come from the existing AX adapter.
        return WindowEnumerator.liveWindow(from: facts, frameOverride: privateFrame)
    }

    /// Reads the live AX semantics for a set of windows after one WindowServer frame snapshot.
    ///
    /// CG metadata is enumerated once. The private frame query is also issued once; any missing,
    /// rejected or unavailable frame falls back to the existing AX frame read for that window only.
    public func liveWindows(_ windowIDs: [WindowID]) -> [WindowID: LiveWindow] {
        guard !windowIDs.isEmpty else { return [:] }
        let started = CFAbsoluteTimeGetCurrent()
        defer {
            SpoolPerformanceMetrics.shared.recordDesktopBatchRead(
                milliseconds: (CFAbsoluteTimeGetCurrent() - started) * 1_000
            )
        }
        let requested = Set(windowIDs)
        let factsByID = Dictionary(
            uniqueKeysWithValues: WindowEnumerator.enumerateWindows()
                .filter { requested.contains($0.id) }
                .map { ($0.id, $0) }
        )
        guard !factsByID.isEmpty else { return [:] }

        let knownBounds = Dictionary(
            uniqueKeysWithValues: factsByID.compactMap { id, facts in
                facts.cgBounds.map { (id, $0) }
            }
        )
        let privateFrames = windowServerAccess.readFrames(
            for: Array(factsByID.keys),
            knownBounds: knownBounds
        )

        var result: [WindowID: LiveWindow] = [:]
        result.reserveCapacity(factsByID.count)
        for (id, facts) in factsByID {
            result[id] = WindowEnumerator.liveWindow(
                from: facts,
                frameOverride: privateFrames[id]
            )
        }
        return result
    }

    public func windowIDs(at point: Point) -> [WindowID] {
        WindowEnumerator.windowIDs(at: point)
    }

    public func limits(of windowID: WindowID) -> WindowLimits {
        guard let facts = WindowEnumerator.findWindow(by: windowID) else {
            return WindowLimits()
        }
        let element = WindowEnumerator.resolveAXElement(for: facts)
        let isResizable = element.map {
            AccessibilityBridge.isSettable(kAXSizeAttribute as CFString, on: $0)
        } ?? true

        // 不可缩放的窗口，最小与最大都等于当前尺寸。
        if !isResizable,
           let element,
           let current = AccessibilityBridge.getSizeAttribute(kAXSizeAttribute as CFString, from: element) {
            return WindowLimits(
                minWidth: Double(current.width),
                minHeight: Double(current.height),
                maxWidth: Double(current.width),
                maxHeight: Double(current.height)
            )
        }

        // 1. An unavailable WindowServer query means all four endpoints are unknown, not unbounded.
        let serverLimits = windowServerAccess.queryConstraints(windowID: windowID) ?? WindowLimits()

        // 2. Merge Accessibility's answer field-by-field. Unknown fields stay unknown; finite
        // minima are conservatively raised and finite maxima lowered by `merged(with:)`.
        var axLimits = WindowLimits()
        if let element {
            if let axMin = AccessibilityBridge.getSizeAttribute("AXMinSize" as CFString, from: element) {
                axLimits.minWidth = axMin.width > 0 ? .finite(Double(axMin.width)) : .unbounded
                axLimits.minHeight = axMin.height > 0 ? .finite(Double(axMin.height)) : .unbounded
            }
            if let axMax = AccessibilityBridge.getSizeAttribute("AXMaxSize" as CFString, from: element) {
                axLimits.maxWidth = axMax.width > 0 && axMax.width < 50000
                    ? .finite(Double(axMax.width))
                    : .unbounded
                axLimits.maxHeight = axMax.height > 0 && axMax.height < 50000
                    ? .finite(Double(axMax.height))
                    : .unbounded
            }
        }

        return serverLimits.merged(with: axLimits)
    }

    public func focusedWindow() -> LiveWindow? {
        WindowEnumerator.focusedWindow()
    }

    // MARK: - Displays and Spaces

    /// 列出所有显示器及其 Space 事实。
    ///
    /// `NSScreen` 只在这里出现：AppKit 的全局坐标（左下原点、Y 向上）在这一处翻转成引擎坐标
    /// （左上原点、Y 向下）。Space 顺序与当前 Space 来自 `SLSCopyManagedDisplaySpaces`；该私有
    /// 符号不可用时两者为空，但显示器本身仍然列得出来。
    public func displays() -> [DisplayInfo] {
        let screens = NSScreen.screens
        guard !screens.isEmpty else { return [] }

        // AppKit 全局坐标以主屏左下角为原点，主屏的顶边就是 Y 翻转常量。
        let primaryHeight = screens.first?.frame.maxY ?? 0
        let managed = windowServerAccess.managedDisplaySpaces()
        let mainScreen = NSScreen.main

        return screens.map { screen in
            let cgDisplayID = (screen.deviceDescription[NSDeviceDescriptionKey("NSScreenNumber")] as? NSNumber)?
                .uint32Value
            let bridgedID = cgDisplayID.flatMap { DisplayBridge.displayID(forDisplay: $0) }
            let isPrimary = screen === screens.first

            // 主屏标识在部分系统上是字面量 "Main"。把这种条目与主屏配对，但保留它报告的字符串
            // 作为 DisplayID：下游只需要一个与读数层一致的键，不假设它长得像 UUID。
            let matched = bridgedID.flatMap { id in
                managed.first { $0.displayID == id }
            } ?? (isPrimary ? managed.first { $0.displayID.rawValue == "Main" } : nil)

            return DisplayInfo(
                id: matched?.displayID ?? bridgedID ?? DisplayID(screen.localizedName ?? ""),
                frame: engineRect(screen.frame, primaryHeight: primaryHeight),
                visibleFrame: engineRect(screen.visibleFrame, primaryHeight: primaryHeight),
                menuBarHeight: Double(screen.frame.maxY - screen.visibleFrame.maxY),
                spaces: matched?.spaces ?? [],
                currentSpace: matched?.currentSpace,
                name: screen.localizedName,
                isActive: mainScreen.map { screen === $0 } ?? isPrimary
            )
        }
    }

    public func spaces(on display: DisplayID) -> [SpaceID] {
        displays().first(where: { $0.id == display })?.spaces ?? []
    }

    public func currentSpace(on display: DisplayID) -> SpaceID? {
        displays().first(where: { $0.id == display })?.currentSpace
    }

    public func menuBarHeight(on display: DisplayID) -> Double? {
        displays().first(where: { $0.id == display })?.menuBarHeight
    }

    public func activeSpace() -> SpaceID {
        windowServerAccess.activeSpace()
    }

    public func spaces(ofWindow windowID: WindowID) -> [SpaceID] {
        if let spaces = windowServerAccess.readSpaces(for: [windowID])?[windowID] {
            return spaces
        }
        return SkyLightBridge.spacesForWindow(windowID: windowID)
    }

    public func spaces(ofWindows windowIDs: [WindowID]) -> [WindowID: [SpaceID]] {
        if let privateResult = windowServerAccess.readSpaces(for: windowIDs) {
            return privateResult
        }
        return Dictionary(uniqueKeysWithValues: windowIDs.map { id in
            (id, SkyLightBridge.spacesForWindow(windowID: id))
        })
    }

    public func displays(ofWindows windowIDs: [WindowID]) -> [WindowID: DisplayID] {
        if let privateResult = windowServerAccess.readDisplays(for: windowIDs) {
            return privateResult
        }

        let allDisplays = displays()
        let facts = Dictionary(
            uniqueKeysWithValues: WindowEnumerator.enumerateWindows()
                .filter { windowIDs.contains($0.id) }
                .map { ($0.id, $0) }
        )
        var result: [WindowID: DisplayID] = [:]
        for windowID in windowIDs {
            guard let frame = facts[windowID]?.cgBounds else { continue }
            let matches = allDisplays.compactMap { display -> (DisplayID, Double)? in
                guard display.frame.intersects(frame) else { return nil }
                let intersection = max(0, min(frame.maxX, display.frame.maxX) - max(frame.minX, display.frame.minX))
                    * max(0, min(frame.maxY, display.frame.maxY) - max(frame.minY, display.frame.minY))
                return (display.id, intersection)
            }
            if let best = matches.max(by: { $0.1 < $1.1 }) {
                result[windowID] = best.0
            }
        }
        return result
    }

    public func pointerLocation() -> Point {
        // 生产实现：`NSEvent.mouseLocation` 的全局 Y 以主屏左下角为原点，翻转成引擎坐标
        // （左上原点、Y 向下）。翻转常量是主屏高度，不是鼠标所在屏的高度。
        let mouse = NSEvent.mouseLocation
        let flipHeight = NSScreen.screens.first?.frame.maxY ?? 0
        return Point(x: Double(mouse.x), y: Double(flipHeight - mouse.y))
    }

    public func switchSpace(to space: SpaceID, on display: DisplayID) -> SpaceSwitchOutcome {
        // 切换 Space 是事件注入，只能在真机验证。本阶段定型接口，实现明确返回"不支持"，
        // 不抛异常也不假装成功。
        .unsupported
    }

    /// 把一块 AppKit 屏幕矩形翻转成引擎坐标：左上原点、Y 向下。
    private func engineRect(_ appKitRect: NSRect, primaryHeight: CGFloat) -> Rect {
        Rect(
            x: Double(appKitRect.minX),
            y: Double(primaryHeight - appKitRect.maxY),
            width: Double(appKitRect.width),
            height: Double(appKitRect.height)
        )
    }
}
