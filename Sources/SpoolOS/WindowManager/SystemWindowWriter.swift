import Foundation
import ApplicationServices
import AppKit

/// 写入 port 的生产实现。
///
/// `place` 走的是完整稳定化协议，与旧的 `Window.setFrame` 一致：先预置原点给窗口留出扩展空间，
/// 再改尺寸，再把原点钉回目标位置，最后读回尺寸，必要时重试一次。macOS 在靠近屏幕边缘时会按
/// WindowServer 的边界夹住写入，这三步就是为此存在的。
public struct SystemWindowWriter: WindowWriting {

    private let desktop: DesktopReading

    public init(desktop: DesktopReading = SystemDesktop()) {
        self.desktop = desktop
    }

    public func place(_ windowID: WindowID, at frame: Rect, clamping: Bool) throws {
        guard let element = WindowEnumerator.resolveAXElement(forWindowID: windowID) else {
            throw SpoolError.windowNotFound(windowID)
        }

        let targetSize = clamping ? desktop.limits(of: windowID).clamp(frame.size) : frame.size

        // 1. 预置原点，让窗口在展开时不会先撞到屏幕边缘。
        try? AccessibilityBridge.setPointAttribute(
            kAXPositionAttribute as CFString,
            value: frame.origin.cgPoint,
            on: element
        )

        // 2. 改尺寸。无法缩放时会在这里抛出，调用方据此报告系统拒绝了写入。
        try AccessibilityBridge.setSizeAttribute(
            kAXSizeAttribute as CFString,
            value: targetSize.cgSize,
            on: element
        )

        // 3. 把原点钉回目标位置。
        try AccessibilityBridge.setPointAttribute(
            kAXPositionAttribute as CFString,
            value: frame.origin.cgPoint,
            on: element
        )

        // 4. 读回尺寸。Electron / Chromium 应用的尺寸写入会延迟或夹住，重试一次。
        //
        // 阈值走 `WindowWriteTolerance.size`，与 `LayoutApplier.sizeTolerance` 是同一个量：差在
        // 它以内时，写这一侧认为写入已经到位、布局那一侧也必须认为窗口还在位上，否则布局会每
        // 0.3s 重写一次注定被夹住的尺寸。
        let tolerance = WindowWriteTolerance.size
        if let current = AccessibilityBridge.getSizeAttribute(kAXSizeAttribute as CFString, from: element),
           abs(current.width - targetSize.width) > tolerance || abs(current.height - targetSize.height) > tolerance {
            try? AccessibilityBridge.setSizeAttribute(
                kAXSizeAttribute as CFString,
                value: targetSize.cgSize,
                on: element
            )
        }
    }

    public func park(_ windowID: WindowID, at frame: Rect) throws {
        try place(windowID, at: frame, clamping: false)
    }

    public func raise(_ windowID: WindowID) throws {
        guard let element = WindowEnumerator.resolveAXElement(forWindowID: windowID) else {
            throw SpoolError.windowNotFound(windowID)
        }
        try AccessibilityBridge.performAction(kAXRaiseAction as CFString, on: element)
    }

    public func activate(_ windowID: WindowID) throws {
        guard let facts = WindowEnumerator.findWindow(by: windowID) else {
            throw SpoolError.windowNotFound(windowID)
        }
        if let app = NSRunningApplication(processIdentifier: facts.pid.rawValue) {
            app.activate(options: [.activateIgnoringOtherApps])
        }
        guard let element = WindowEnumerator.resolveAXElement(for: facts) else {
            throw SpoolError.windowNotFound(windowID)
        }
        try AccessibilityBridge.performAction(kAXRaiseAction as CFString, on: element)
        _ = AXUIElementSetAttributeValue(element, kAXMainAttribute as CFString, kCFBooleanTrue)
        _ = AXUIElementSetAttributeValue(element, kAXFocusedAttribute as CFString, kCFBooleanTrue)
    }

    public func minimize(_ windowID: WindowID) throws {
        guard let element = WindowEnumerator.resolveAXElement(forWindowID: windowID) else {
            throw SpoolError.windowNotFound(windowID)
        }
        let error = AXUIElementSetAttributeValue(element, kAXMinimizedAttribute as CFString, kCFBooleanTrue)
        guard error == .success else {
            throw SpoolError.axError(code: error.rawValue, message: "Failed to minimize \(windowID).")
        }
    }
}
