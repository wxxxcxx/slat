import Foundation
import ApplicationServices
import AppKit

/// 写入 port 的生产实现。
///
/// `place` 走的是完整稳定化协议，与旧的 `Window.setFrame` 一致：先预置原点给窗口留出扩展空间，
/// 再改尺寸，再把原点钉回目标位置，最后读回**整帧**，必要时把整个协议重发一次。macOS 在靠近屏幕
/// 边缘时会按 WindowServer 的边界夹住写入，这三步就是为此存在的。
///
/// 读回校验覆盖原点，不只是尺寸：09 号票实测（macOS 27.0.1／1920×1080）发现，一次尺寸写入会让
/// 窗口自己回到"缩放前的原点"——窗口从离屏角 (1919,1048) 复原到屏内 (610,306) 时，第 2 步的
/// 尺寸写入把原点弹回了 (610,566) 一类的位置，而第 4 步当时只比对尺寸、认为一切到位。只校验尺寸
/// 就等于对"窗口还在离屏角上、只是换了个大小"这种结果说成功。
///
/// 重试也必须是整协议重发。旧实现在读回不符时只补写一次尺寸，而那次尺寸写入恰好是**把原点弹回
/// 缩放前位置**的那个动作：Zed 与 Telegram 两窗就是这样从"屏内但位置不对"退回到"整窗留在
/// 离屏角"的——票里 4 个漏 2 个，漏的正是这两个。原点不是尺寸写入的附带结果，它必须自己最后写。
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

        // 第一次写入。`runProtocol` 只在系统拒绝写入时抛错；"写进去了但没到位"不抛错，
        // 它由下面的读回决定要不要再发一次。
        try runProtocol(on: element, origin: frame.origin.cgPoint, size: targetSize.cgSize)

        // 读回整帧。尺寸与原点都要到位才算数：只比尺寸的话，"尺寸对了、原点留在缩放前的位置"
        // 会被判成成功，而那是 09 号票里窗口没回到屏内的实际形态。
        if !readbackAgrees(element, origin: frame.origin.cgPoint, size: targetSize.cgSize) {
            // 整协议重发，而不是只补写尺寸：补写尺寸会再次把原点弹回缩放前的位置，
            // 等于把窗口从"屏内但位置不对"退回"整窗留在离屏角"。原点必须在最后重新钉一次。
            try runProtocol(on: element, origin: frame.origin.cgPoint, size: targetSize.cgSize)
        }
    }

    /// 一次稳定化写入：预置原点、改尺寸、钉回原点。
    ///
    /// 三步都传播系统错误。旧实现在第 1、3 步用 `try?` 吞掉错误，于是"原点被拒"这条真实失败
    /// 既不产生错误、也不产生诊断、还不影响返回值——写进尺寸就算成功。09 号票要求返回值不再撒谎，
    /// 所以这里不再吞。
    ///
    /// 三步一视同仁地抛，是因为它们对调用方是同一件坏事："这次没摆到目标上"。分开处理会让某个
    /// 步骤的失败继续静默下去，而 `LayoutApplier` 与 `SafetyRestorer` 都已经把"这次写入没成"
    /// 当作整体来处理（前者报 `error` 并继续这一趟，后者计入未复原）。
    private func runProtocol(on element: AXUIElement, origin: CGPoint, size: CGSize) throws {
        try AccessibilityBridge.setPointAttribute(kAXPositionAttribute as CFString, value: origin, on: element)
        try AccessibilityBridge.setSizeAttribute(kAXSizeAttribute as CFString, value: size, on: element)
        try AccessibilityBridge.setPointAttribute(kAXPositionAttribute as CFString, value: origin, on: element)
    }

    /// 读回整帧并与目标比较：原点用 `WindowWriteTolerance.origin`，尺寸用 `WindowWriteTolerance.size`。
    ///
    /// 读不到任何一侧都算"没到位"：读不到不是证据，而这里的返回值会被当成"窗口已经在那里了"。
    private func readbackAgrees(_ element: AXUIElement, origin: CGPoint, size: CGSize) -> Bool {
        guard let currentOrigin = AccessibilityBridge.getPointAttribute(
            kAXPositionAttribute as CFString,
            from: element
        ) else { return false }
        guard let currentSize = AccessibilityBridge.getSizeAttribute(
            kAXSizeAttribute as CFString,
            from: element
        ) else { return false }

        let originOK = abs(currentOrigin.x - origin.x) <= WindowWriteTolerance.origin
            && abs(currentOrigin.y - origin.y) <= WindowWriteTolerance.origin
        let sizeOK = abs(currentSize.width - size.width) <= WindowWriteTolerance.size
            && abs(currentSize.height - size.height) <= WindowWriteTolerance.size
        return originOK && sizeOK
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
