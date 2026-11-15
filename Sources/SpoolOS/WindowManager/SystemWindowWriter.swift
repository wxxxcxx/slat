import Foundation
import ApplicationServices
import AppKit

/// 写入 port 的生产实现。
///
/// `place` 先用原有三步稳定化协议快速处理大多数窗口：预置原点、改尺寸、再钉回原点。macOS 在靠
/// 近屏幕边缘时可能按 WindowServer 的边界夹住写入，这三步就是为此存在的。
///
/// 读回校验覆盖原点，不只是尺寸：09 号票实测（macOS 27.0.1／1920×1080）发现，一次尺寸写入会让
/// 窗口自己回到"缩放前的原点"。只校验尺寸就等于对"窗口还在离屏角上、只是换了个大小"这种结果说成功。
///
/// 有些应用（已实测 Zed）的移动和 resize 是异步完成的：连续写入会互相覆盖，立即读回只会看到中间
/// 尺寸。快路径读回不符时进入慢路径，给 origin 与 size 各留出稳定时间，再重发并确认。慢路径只在
/// 快路径失败后支付，正常窗口不受影响；永久夹住写入时仍由布局层的 Unconfirmed Give-Up 止住重试。
public struct SystemWindowWriter: WindowWriting {

    private final class InteractiveElementCache: @unchecked Sendable {
        private let lock = NSLock()
        private var elements: [WindowID: AXUIElement] = [:]

        func element(for windowID: WindowID) -> AXUIElement? {
            lock.lock()
            defer { lock.unlock() }
            return elements[windowID]
        }

        func store(_ element: AXUIElement, for windowID: WindowID) {
            lock.lock()
            elements[windowID] = element
            lock.unlock()
        }

        func remove(_ windowID: WindowID) {
            lock.lock()
            elements.removeValue(forKey: windowID)
            lock.unlock()
        }

        func removeAll() {
            lock.lock()
            elements.removeAll(keepingCapacity: true)
            lock.unlock()
        }
    }

    private let desktop: DesktopReading
    private let windowServerAccess: WindowServerAccess
    private let enhancedUIScope: AXEnhancedUIScope
    private let privateWriteDispatcher: PrivateWindowWriteDispatcher
    private let interactiveElementCache = InteractiveElementCache()

    public init(desktop: DesktopReading = SystemDesktop()) {
        self.desktop = desktop
        self.windowServerAccess = .production
        self.enhancedUIScope = .production
        self.privateWriteDispatcher = .production
    }

    init(
        desktop: DesktopReading,
        windowServerAccess: WindowServerAccess,
        enhancedUIScope: AXEnhancedUIScope,
        privateWriteDispatcher: PrivateWindowWriteDispatcher
    ) {
        self.desktop = desktop
        self.windowServerAccess = windowServerAccess
        self.enhancedUIScope = enhancedUIScope
        self.privateWriteDispatcher = privateWriteDispatcher
    }

    public func place(_ windowID: WindowID, at frame: Rect, clamping: Bool) throws {
        interactiveElementCache.remove(windowID)
        guard let facts = WindowEnumerator.findWindow(by: windowID),
              let element = WindowEnumerator.resolveAXElement(for: facts) else {
            throw SpoolError.windowNotFound(windowID)
        }

        let targetSize = clamping ? desktop.limits(of: windowID).clamp(frame.size) : frame.size
        let origin = frame.origin.cgPoint
        let size = targetSize.cgSize
        let target = Rect(origin: Point(origin), size: Size(size))

        // Keep enhanced UI disabled for the whole stabilization protocol, including readback and
        // slow-path retries. Restoring between phases would reintroduce animation and write merging.
        try enhancedUIScope.withApplication(pid: facts.pid) {
            // An admitted private writer is only a candidate, never proof. Accept it only when both
            // WindowServer visual geometry and AX/app geometry converge on the target.
            if case .success = privateWriteDispatcher.place(windowID: windowID, target: target),
               WindowWriteReadback.privateWriteFramesAgree(
                   windowID: windowID,
                   target: target,
                   access: windowServerAccess,
                   axFallback: {
                       readbackAgrees(
                           element,
                           origin: target.origin.cgPoint,
                           size: target.size.cgSize
                       )
                   }
               ) {
                return
            }

            // Fast AX path: most apps apply this synchronously.
            try runProtocol(on: element, origin: origin, size: size)
            if waitForReadback(windowID: windowID, element: element, target: target, timeout: 0.05) {
                return
            }

            // Slow path: some apps animate the move/resize and reset one write if the other arrives
            // before it settles. Zed is one: origin-first immediately keeps its old width, while a
            // position write during resize restores the old size. Give each phase time to land.
            for _ in 0..<2 {
                try runSettledProtocol(on: element, origin: origin, size: size, phaseDelay: 0.2)
                if waitForReadback(windowID: windowID, element: element, target: target, timeout: 0.2) {
                    return
                }
            }
        }
    }

    /// Real-time drag writes intentionally stop after the three AX geometry writes.
    ///
    /// Readback, enhanced-UI toggles and slow-path stabilization are correctness mechanisms for a settled
    /// layout, not interactive rendering. Paying three cross-process round trips per mouse event was enough
    /// to keep the main thread busy for the whole drag and leave a spinner behind. The next ordinary layout
    /// pass confirms the final geometry.
    public func placeDuringInteractiveResize(_ windowID: WindowID, at frame: Rect, clamping: Bool) throws {
        let element: AXUIElement
        if let cached = interactiveElementCache.element(for: windowID) {
            element = cached
        } else {
            guard let facts = WindowEnumerator.findWindow(by: windowID),
                  let resolved = WindowEnumerator.resolveAXElement(for: facts) else {
                throw SpoolError.windowNotFound(windowID)
            }
            interactiveElementCache.store(resolved, for: windowID)
            element = resolved
        }

        let targetSize = clamping ? desktop.limits(of: windowID).clamp(frame.size) : frame.size
        do {
            // Two writes are enough for a live frame: size first, then pin the final origin. The settled path
            // keeps its origin-size-origin protocol for screen-edge clamping; paying it on every drag event was
            // the difference between interactive and visibly stepped resizing.
            try AccessibilityBridge.setSizeAttribute(
                kAXSizeAttribute as CFString,
                value: targetSize.cgSize,
                on: element
            )
            try AccessibilityBridge.setPointAttribute(
                kAXPositionAttribute as CFString,
                value: frame.origin.cgPoint,
                on: element
            )
        } catch {
            interactiveElementCache.remove(windowID)
            throw error
        }
    }

    public func beginInteractiveResize(_ windowIDs: [WindowID]) {
        interactiveElementCache.removeAll()
        for windowID in windowIDs {
            guard let facts = WindowEnumerator.findWindow(by: windowID),
                  let element = WindowEnumerator.resolveAXElement(for: facts) else {
                continue
            }
            interactiveElementCache.store(element, for: windowID)
        }
    }

    public func endInteractiveResize() {
        interactiveElementCache.removeAll()
    }

    /// The original three-step protocol: give the window room, resize, then pin the origin.
    private func runProtocol(on element: AXUIElement, origin: CGPoint, size: CGSize) throws {
        try AccessibilityBridge.setPointAttribute(kAXPositionAttribute as CFString, value: origin, on: element)
        try AccessibilityBridge.setSizeAttribute(kAXSizeAttribute as CFString, value: size, on: element)
        try AccessibilityBridge.setPointAttribute(kAXPositionAttribute as CFString, value: origin, on: element)
    }

    /// Slow stabilization for apps whose AX writes are animated or otherwise asynchronous.
    ///
    /// The first delay lets the origin move settle; the second lets the resize settle before the
    /// final origin write. Both are only paid after the fast path failed.
    private func runSettledProtocol(
        on element: AXUIElement,
        origin: CGPoint,
        size: CGSize,
        phaseDelay: TimeInterval
    ) throws {
        try AccessibilityBridge.setPointAttribute(kAXPositionAttribute as CFString, value: origin, on: element)
        Thread.sleep(forTimeInterval: phaseDelay)
        try AccessibilityBridge.setSizeAttribute(kAXSizeAttribute as CFString, value: size, on: element)
        Thread.sleep(forTimeInterval: phaseDelay)
        try AccessibilityBridge.setPointAttribute(kAXPositionAttribute as CFString, value: origin, on: element)
    }

    /// Polls the readback after a write. This handles apps that settle a little after the AX call
    /// returns, while keeping the common already-applied case fast.
    private func waitForReadback(
        windowID: WindowID,
        element: AXUIElement,
        target: Rect,
        timeout: TimeInterval
    ) -> Bool {
        let started = CFAbsoluteTimeGetCurrent()
        defer {
            SpoolPerformanceMetrics.shared.recordPlaceReadback(
                milliseconds: (CFAbsoluteTimeGetCurrent() - started) * 1_000
            )
        }
        let deadline = Date().addingTimeInterval(timeout)
        repeat {
            if WindowWriteReadback.agrees(
                windowID: windowID,
                target: target,
                access: windowServerAccess,
                axFallback: {
                    readbackAgrees(
                        element,
                        origin: target.origin.cgPoint,
                        size: target.size.cgSize
                    )
                }
            ) {
                return true
            }
            usleep(20_000)
        } while Date() < deadline
        return WindowWriteReadback.agrees(
            windowID: windowID,
            target: target,
            access: windowServerAccess,
            axFallback: {
                readbackAgrees(
                    element,
                    origin: target.origin.cgPoint,
                    size: target.size.cgSize
                )
            }
        )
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


/// Chooses the cheapest trustworthy readback for one placement stage.
///
/// A WindowServer frame that already agrees with the target is sufficient evidence and skips the
/// cross-process AX reads. Everything else—missing symbols, malformed data, a stale frame or a frame
/// outside the existing tolerance—falls through to the same AX readback used before this fast path.
enum WindowWriteReadback {
    static func agrees(
        windowID: WindowID,
        target: Rect,
        access: WindowServerAccess,
        axFallback: () -> Bool
    ) -> Bool {
        if case .frame(let actual) = access.readFrame(for: windowID, knownBounds: target),
           frameAgrees(actual, target: target) {
            return true
        }
        return axFallback()
    }

    static func frameAgrees(_ actual: Rect, target: Rect) -> Bool {
        abs(actual.x - target.x) <= WindowWriteTolerance.origin
            && abs(actual.y - target.y) <= WindowWriteTolerance.origin
            && abs(actual.width - target.width) <= WindowWriteTolerance.size
            && abs(actual.height - target.height) <= WindowWriteTolerance.size
    }

    /// Private writes must be confirmed by both sources; either one alone can hide compositor/app
    /// divergence and therefore is not enough to avoid the AX fallback.
    static func privateWriteFramesAgree(
        windowID: WindowID,
        target: Rect,
        access: WindowServerAccess,
        axFallback: () -> Bool
    ) -> Bool {
        let windowServerAgrees: Bool
        if case .frame(let actual) = access.readFrame(for: windowID, knownBounds: target) {
            windowServerAgrees = frameAgrees(actual, target: target)
        } else {
            windowServerAgrees = false
        }
        let axAgrees = axFallback()
        return windowServerAgrees && axAgrees
    }
}
