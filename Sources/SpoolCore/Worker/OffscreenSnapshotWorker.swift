import SpoolOS
import Foundation
import CoreGraphics

/// Independent background worker thread decoupling UI dragging from offscreen window resizing & snapshot capture.
///
/// Implements Producer-Consumer architecture from .scratch/layout-core/spec.md §3:
/// - Priority 1 (Aspect-Ratio Sync): Detects when container aspect-ratio changes, resizes the offscreen window and captures a fresh snapshot.
/// - Priority 2 (Live Content Refresh): Periodically captures the newest frame of running background apps (e.g. terminals compiling, video, logs).
/// - Pushes fresh snapshots asynchronously to the main UI without blocking interactive 120fps window drags.
public final class OffscreenSnapshotWorker: @unchecked Sendable {
    public struct ProxyTarget: Sendable {
        public let windowID: WindowID
        public var targetAspectRatio: Double
        public var bestCaptureSize: Size
        public var lastCapturedRatio: Double?

        public init(
            windowID: WindowID,
            targetAspectRatio: Double,
            bestCaptureSize: Size
        ) {
            self.windowID = windowID
            self.targetAspectRatio = targetAspectRatio
            self.bestCaptureSize = bestCaptureSize
            self.lastCapturedRatio = nil
        }
    }

    private let lock = NSLock()
    private var targets: [WindowID: ProxyTarget] = [:]
    private var timer: DispatchSourceTimer?
    private let workerQueue = DispatchQueue(label: "com.spool.OffscreenSnapshotWorker", qos: .userInitiated)

    /// 读活窗口状态与写窗口几何的接口。后台队列上的循环也只经这两条接口碰系统。
    private let desktop: DesktopReading
    private let writer: WindowWriting

    /// 取一帧截图的接口。三种结果各有去向：成功更新替身内容，缺权限降级成纯图标，其余这一拍跳过。
    private let capture: Capture

    /// 失败与状态转移的报告口。缺权限是用户看得见而引擎无能为力的状态，所以记 `error`。
    private let diagnostics: DiagnosticsReporting

    public var refreshIntervalMs: Int = 500

    /// Callback invoked when a fresh snapshot has been captured for an offscreen proxy window.
    public var onSnapshotReady: (@Sendable (WindowID, WindowScreenshot) -> Void)?

    /// 截图因缺屏幕录制权限失败时的上报入口。
    ///
    /// 与 `onSnapshotReady` 分开，因为两者的后果相反：前者换掉替身的内容，后者只能把替身降级成纯图标，
    /// 等权限恢复后下一拍再拍。
    public var onPermissionDenied: (@Sendable (WindowID) -> Void)?

    public init(
        refreshIntervalMs: Int = 500,
        desktop: DesktopReading = SystemDesktop(),
        writer: WindowWriting = SystemWindowWriter(),
        capture: Capture = SystemCapture(),
        diagnostics: DiagnosticsReporting = NoopDiagnostics()
    ) {
        self.refreshIntervalMs = refreshIntervalMs
        self.desktop = desktop
        self.writer = writer
        self.capture = capture
        self.diagnostics = diagnostics
    }

    /// Starts the background inspection and snapshot refresh loop.
    public func start() {
        lock.lock()
        defer { lock.unlock() }

        guard timer == nil else { return }

        let t = DispatchSource.makeTimerSource(queue: workerQueue)
        t.schedule(
            deadline: .now() + .milliseconds(100),
            repeating: .milliseconds(refreshIntervalMs),
            leeway: .milliseconds(50)
        )
        t.setEventHandler { [weak self] in
            self?.performRefreshPass()
        }
        t.resume()
        self.timer = t
    }

    /// Stops the worker thread loop.
    public func stop() {
        lock.lock()
        defer { lock.unlock() }

        timer?.cancel()
        timer = nil
        targets.removeAll()
    }

    /// Registers or updates an offscreen window for continuous aspect ratio synchronization and live capture.
    public func registerOrUpdate(
        windowID: WindowID,
        targetAspectRatio: Double,
        bestCaptureSize: Size
    ) {
        lock.lock()
        if var existing = targets[windowID] {
            existing.targetAspectRatio = targetAspectRatio
            existing.bestCaptureSize = bestCaptureSize
            targets[windowID] = existing
            lock.unlock()
        } else {
            let item = ProxyTarget(
                windowID: windowID,
                targetAspectRatio: targetAspectRatio,
                bestCaptureSize: bestCaptureSize
            )
            targets[windowID] = item
            lock.unlock()

            // Trigger an immediate capture pass for newly registered items
            workerQueue.async { [weak self] in
                self?.captureTarget(item)
            }
        }
    }

    /// Unregisters an offscreen window when its container returns to normal size or the window closes.
    public func unregister(windowID: WindowID) {
        lock.lock()
        defer { lock.unlock() }
        targets.removeValue(forKey: windowID)
    }

    // MARK: - Background Worker Loop

    /// 一拍刷新。
    ///
    /// 生产路径只由 `start()` 的定时器在 worker 队列上调用；测试直接调它推一拍，于是"拍到了帧"与
    /// "缺权限"这两条分支都不必睡真实定时器。
    internal func performRefreshPass() {
        let currentTargets: [ProxyTarget]
        lock.lock()
        currentTargets = Array(targets.values)
        lock.unlock()

        for target in currentTargets {
            captureTarget(target)
        }
    }

    private func captureTarget(_ target: ProxyTarget) {
        guard let live = desktop.window(target.windowID) else { return }

        // Check if aspect ratio needs to be synced
        let needsResize = (target.lastCapturedRatio == nil) ||
            abs((target.lastCapturedRatio ?? 0) - target.targetAspectRatio) > 0.02

        if needsResize, let origin = live.frame?.origin ?? live.cgBounds?.origin {
            // 拍之前先把窗口调成拍摄尺寸。调整被拒不该中断这一拍：拍出来的帧仍是内容，只是比例不理想。
            // 但拒绝要留证据，因为"截图比例总是不对"的根因就在这里。
            do {
                try writer.place(
                    target.windowID,
                    at: Rect(origin: origin, size: target.bestCaptureSize),
                    clamping: false
                )
            } catch let refusal {
                diagnostics.writeRefused(target.windowID, error: refusal, title: live.title)
            }
        }

        // Capture screenshot
        do {
            let screenshot = try capture.capture(windowID: target.windowID)
            lock.lock()
            if var current = targets[target.windowID] {
                current.lastCapturedRatio = target.targetAspectRatio
                targets[target.windowID] = current
            }
            lock.unlock()

            onSnapshotReady?(target.windowID, screenshot)
        } catch CaptureFailure.permissionDenied {
            // 缺权限不是"这一拍先跳过"：再怎么轮询也拍不到，所以把替身降级成纯图标，并留一条用户能与
            // 系统设置对上的 error 记录。目标不从表里摘掉——权限恢复后下一拍成功就会把截图重新呈现上去。
            diagnostics.report(
                DiagnosticEvent(
                    level: .error,
                    message: "缺屏幕录制权限，替身降级为纯图标",
                    fields: [DiagnosticField.window: "\(target.windowID.rawValue)"]
                )
            )
            onPermissionDenied?(target.windowID)
        } catch {
            // 窗口已消失之类：下一拍再试。记 `debug` 而不是静默，因为"反复失败却无人知道"正是本阶段
            // 要消掉的失败模式。这一拍每 0.3 秒都跑，所以先问 `isEnabled`：级别关掉时连字段都不构造。
            guard diagnostics.isEnabled(.debug) else { return }
            diagnostics.report(
                DiagnosticEvent(
                    level: .debug,
                    message: "window capture unavailable",
                    fields: [
                        DiagnosticField.window: "\(target.windowID.rawValue)",
                        DiagnosticField.reason: "\(error)",
                    ]
                )
            )
        }
    }
}
