import SpoolKit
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

    public var refreshIntervalMs: Int = 500

    /// Callback invoked when a fresh snapshot has been captured for an offscreen proxy window.
    public var onSnapshotReady: (@Sendable (WindowID, WindowScreenshot) -> Void)?

    public init(
        refreshIntervalMs: Int = 500,
        desktop: DesktopReading = SystemDesktop(),
        writer: WindowWriting = SystemWindowWriter()
    ) {
        self.refreshIntervalMs = refreshIntervalMs
        self.desktop = desktop
        self.writer = writer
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

    private func performRefreshPass() {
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
            try? writer.place(
                target.windowID,
                at: Rect(origin: origin, size: target.bestCaptureSize),
                clamping: false
            )
        }

        // Capture screenshot
        if let screenshot = SpoolKit.captureWindow(id: target.windowID) {
            lock.lock()
            if var current = targets[target.windowID] {
                current.lastCapturedRatio = target.targetAspectRatio
                targets[target.windowID] = current
            }
            lock.unlock()

            onSnapshotReady?(target.windowID, screenshot)
        }
    }
}
