import Foundation
import ApplicationServices

/// 读数 port 的生产实现。
///
/// 它是引擎之外唯一能读可访问性的地方，所以标准窗口过滤也必须在这里完成：引擎拿到的列表已经过滤过。
/// 显示器与 Space 的读数在 ticket 03 落地；本阶段返回空值，但签名与值类型已经定型。
public struct SystemDesktop: DesktopReading, Sendable {

    public init() {}

    // MARK: - Windows

    public func windows(filter: WindowFilterOptions, on display: DisplayID?) -> [Window] {
        // 按显示器过滤要等显示器读数落地（ticket 03）；现在所有窗口都返回。
        WindowEnumerator.enumerateWindows(filter: filter)
    }

    public func window(_ windowID: WindowID) -> LiveWindow? {
        WindowEnumerator.findLiveWindow(by: windowID)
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

        // 1. 无侵入读取 WindowServer 的约束（AppKit contentMin/Max）
        var serverLimits = SkyLightBridge.queryConstraints(windowID: windowID) ?? WindowLimits()

        // 2. 用可访问性声明的尺寸属性补齐 / 回退
        if let element {
            if let axMin = AccessibilityBridge.getSizeAttribute("AXMinSize" as CFString, from: element) {
                if serverLimits.minWidth == nil && axMin.width > 0 { serverLimits.minWidth = Double(axMin.width) }
                if serverLimits.minHeight == nil && axMin.height > 0 { serverLimits.minHeight = Double(axMin.height) }
            }
            if let axMax = AccessibilityBridge.getSizeAttribute("AXMaxSize" as CFString, from: element) {
                if serverLimits.maxWidth == nil && axMax.width > 0 && axMax.width < 50000 { serverLimits.maxWidth = Double(axMax.width) }
                if serverLimits.maxHeight == nil && axMax.height > 0 && axMax.height < 50000 { serverLimits.maxHeight = Double(axMax.height) }
            }
        }

        return serverLimits
    }

    public func focusedWindow() -> LiveWindow? {
        WindowEnumerator.focusedWindow()
    }

    // MARK: - Displays and Spaces

    public func displays() -> [DisplayInfo] {
        []
    }

    public func spaces(on display: DisplayID) -> [SpaceID] {
        []
    }

    public func currentSpace(on display: DisplayID) -> SpaceID? {
        nil
    }

    public func menuBarHeight(on display: DisplayID) -> Double? {
        nil
    }

    public func activeSpace() -> SpaceID {
        SkyLightBridge.activeSpaceID
    }

    public func spaces(ofWindow windowID: WindowID) -> [SpaceID] {
        SkyLightBridge.spacesForWindow(windowID: windowID)
    }
}
