import Testing
import Foundation
import SpoolKit
@testable import SpoolCore
import SpoolSettings

/// 截图能力 port：断言"后台 worker 拍到的一帧怎么变成替身上的内容"。
///
/// 旧的截图调用把"拍到了"与"没有权限"折成同一个 `nil`，于是引擎没法区分"这一拍先跳过"与"用户没
/// 授权"。这条 port 用 `throws` 把两者分开，三种结果于是各自有可断言的去向。
///
/// Tracing:
/// - `Sources/SpoolKit/OS/Capture.swift` — 协议与两个失败原因。
/// - `Sources/SpoolKit/OS/SystemCapture.swift` — 唯一调用 ScreenCaptureKit 的地方。
/// - `Sources/SpoolCore/Worker/OffscreenSnapshotWorker.swift` — 三种结果的去向。
/// - `Sources/SpoolCore/Floating/ManagedWindows.swift` — 缺权限时再呈现一次纯图标。
/// - `.scratch/architecture-reset/issues/05-screen-capture-kit.md` — 测试一节。
@Suite("Screen capture goes through a port")
struct ScreenCaptureTests {

    // MARK: - Fixture

    private static let screen = Rect(x: 0, y: 0, width: 1000, height: 800)
    private static let config = LayoutConfig(padding: LayoutPadding(all: 12), gap: 12)

    /// 一帧假截图。内容无所谓：断言只关心"有没有帧"，以及替身呈现的是不是它。
    private static func frame() -> WindowScreenshot {
        WindowScreenshot(data: Data([0x89, 0x50, 0x4E, 0x47, 0x01]), pixelWidth: 1600, pixelHeight: 1200)
    }

    private static func display() -> DisplayInfo {
        DisplayInfo(
            id: DisplayID("test"),
            frame: screen,
            visibleFrame: screen,
            menuBarHeight: 0,
            spaces: [SpaceID(1)],
            currentSpace: SpaceID(1),
            name: "Test",
            isActive: true
        )
    }

    /// 一个最小尺寸比容器大的窗口：容器装不下它，必然降级成代理。
    private static func tooBigWindow(_ id: WindowID, frame: Rect) -> (LiveWindow, WindowLimits) {
        let facts = Window(
            id: id,
            pid: 999,
            appName: "Synthetic",
            layer: .normal,
            isOnScreen: true,
            snapshot: nil,
            cgBounds: frame
        )
        let live = LiveWindow(
            facts: facts,
            frame: frame,
            title: "Synthetic",
            subrole: "AXStandardWindow",
            isMovable: true,
            isResizable: true,
            isMinimized: false,
            isFullScreen: false
        )
        return (live, WindowLimits(minWidth: 1500, minHeight: 1200))
    }

    /// 一条布局，只有一个叶容器，容器矩形 = 屏幕内缩 padding。
    private static func singleLeafTree(_ id: WindowID) -> ContainerTree {
        let tree = ContainerTree(config: config)
        tree.insertDwindle(windowIDs: [id], in: screen)
        return tree
    }

    /// 装配整条引擎的一条布局，返回立起来的 `ManagedWindows`，供测试手推截图轮询。
    @MainActor
    private static func apply(
        windowID: WindowID,
        tree: ContainerTree,
        desktop: FakeDesktop,
        writer: FakeWindowWriter,
        presenter: FakeStandInPresenter,
        diagnostics: FakeDiagnostics,
        capture: FakeCapture
    ) -> ManagedWindows {
        let managed = ManagedWindows(
            snapshotRefreshIntervalMilliseconds: 100_000,
            desktop: desktop,
            writer: writer,
            standIns: presenter,
            capture: capture,
            diagnostics: diagnostics
        )
        LayoutApplier.apply(
            tree: tree,
            managed: managed,
            config: config,
            geometry: ScreenGeometry.target(in: [display()]),
            desktop: desktop,
            writer: writer,
            diagnostics: diagnostics
        )
        return managed
    }

    /// 等日志满足条件。
    ///
    /// 不睡真实定时器：后台 worker 的回调把事件交到主执行器上，这里只让出执行权，让那一跳跑完。
    @MainActor
    private static func waitFor(
        in log: OrderedEventLog,
        upTo spins: Int = 2_000,
        _ match: (OrderedEventLog) -> Bool
    ) async -> Bool {
        for _ in 0..<spins {
            if match(log) { return true }
            await Task.yield()
        }
        return match(log)
    }

    /// 最近一次带帧的截图替身呈现。
    @MainActor
    private static func presentedFrame(in log: OrderedEventLog) -> OrderedEventLog.StandInEvent? {
        log.standIns.reversed().first { event in
            guard case .present(.snapshot(let screenshot)) = event.kind else { return false }
            return screenshot != nil
        }
    }

    // MARK: - 1. 模糊截图代理 + 假截图成功

    @Test("a successful capture presents the frame on the blur snapshot proxy")
    @MainActor
    func successfulCapturePresentsFrameOnProxy() async throws {
        let id: WindowID = 5_500_001
        let log = OrderedEventLog()
        let desktop = FakeDesktop(log: log)
        let writer = FakeWindowWriter(log: log, desktop: desktop)
        let presenter = FakeStandInPresenter(log: log)
        let diagnostics = FakeDiagnostics(log: log)
        let capture = FakeCapture(log: log)

        let (live, limits) = Self.tooBigWindow(id, frame: Rect(x: 0, y: 0, width: 1600, height: 1200))
        desktop.insert(live, limits: limits)

        let tree = Self.singleLeafTree(id)
        let managed = Self.apply(
            windowID: id,
            tree: tree,
            desktop: desktop,
            writer: writer,
            presenter: presenter,
            diagnostics: diagnostics,
            capture: capture
        )

        // 布局那一刻还没有帧，先呈现一次不带帧的截图替身。
        #expect(log.standIns.contains { $0.kind == .present(.snapshot(nil)) })

        let frame = Self.frame()
        capture.succeed(id, with: frame)

        // 手推一拍：不睡真实定时器，直接调 worker 的刷新入口。
        managed.performSnapshotRefreshPass()

        _ = await Self.waitFor(in: log) { $0.captures.contains { $0.windowID == id } }
        let captured = try #require(log.captures.last)
        #expect(captured.windowID == id)
        #expect(captured.outcome == .ok, "the port reports a success, not a silent nil")

        _ = await Self.waitFor(in: log) { Self.presentedFrame(in: $0) != nil }
        let last = try #require(Self.presentedFrame(in: log))
        guard case .present(.snapshot(let screenshot)) = last.kind, let screenshot else {
            Issue.record("the stand-in was not presented with a frame")
            return
        }
        #expect(last.windowID == id)
        #expect(screenshot.data == frame.data, "the stand-in shows the frame the port returned")
        #expect(presenter.presented[id] != nil)
    }

    // MARK: - 2. 缺权限 → 纯图标 + error 诊断

    @Test("a capture without screen recording permission degrades the proxy to icon-only")
    @MainActor
    func permissionDeniedDegradesProxyToIconOnly() async throws {
        let id: WindowID = 5_500_002
        let log = OrderedEventLog()
        let desktop = FakeDesktop(log: log)
        let writer = FakeWindowWriter(log: log, desktop: desktop)
        let presenter = FakeStandInPresenter(log: log)
        let diagnostics = FakeDiagnostics(log: log)
        let capture = FakeCapture(log: log)

        let (live, limits) = Self.tooBigWindow(id, frame: Rect(x: 0, y: 0, width: 1600, height: 1200))
        desktop.insert(live, limits: limits)

        let managed = Self.apply(
            windowID: id,
            tree: Self.singleLeafTree(id),
            desktop: desktop,
            writer: writer,
            presenter: presenter,
            diagnostics: diagnostics,
            capture: capture
        )

        capture.fail(id, with: .permissionDenied)
        managed.performSnapshotRefreshPass()

        _ = await Self.waitFor(in: log) {
            $0.standIns.contains { event in
                event.windowID == id && event.kind == .present(.iconOnly)
            }
        }
        let degraded = try #require(log.standIns.last { $0.windowID == id })
        #expect(degraded.kind == .present(.iconOnly), "a proxy that cannot be captured shows its icon instead")
        #expect(degraded.frame != nil, "the degradation keeps the rect the stand-in already occupies")

        let failures = log.diagnostics.filter { $0.level == .error }
        let reported = try #require(failures.first)
        #expect(reported.message.contains("缺屏幕录制权限"), "the diagnostic names the cause the user must fix")
        #expect(reported.fields["window"] == "\(id.rawValue)")
    }

    // MARK: - 3. 权限恢复 → 重新呈现模糊截图代理

    @Test("a proxy degraded by a missing permission comes back as a snapshot once it is granted")
    @MainActor
    func grantedPermissionRestoresSnapshotProxy() async throws {
        let id: WindowID = 5_500_003
        let log = OrderedEventLog()
        let desktop = FakeDesktop(log: log)
        let writer = FakeWindowWriter(log: log, desktop: desktop)
        let presenter = FakeStandInPresenter(log: log)
        let diagnostics = FakeDiagnostics(log: log)
        let capture = FakeCapture(log: log)

        let (live, limits) = Self.tooBigWindow(id, frame: Rect(x: 0, y: 0, width: 1600, height: 1200))
        desktop.insert(live, limits: limits)

        let managed = Self.apply(
            windowID: id,
            tree: Self.singleLeafTree(id),
            desktop: desktop,
            writer: writer,
            presenter: presenter,
            diagnostics: diagnostics,
            capture: capture
        )

        // 注册那一刻 worker 会自己先拍一次。先等它落地，后面两拍的次序才是我们推的那两拍。
        _ = await Self.waitFor(in: log) { $0.captures.contains { $0.windowID == id } }

        // 第一拍：缺权限，替身降级成纯图标。
        capture.fail(id, with: .permissionDenied)
        managed.performSnapshotRefreshPass()

        _ = await Self.waitFor(in: log) {
            $0.standIns.contains { event in
                event.windowID == id && event.kind == .present(.iconOnly)
            }
        }
        #expect(log.standIns.last { $0.windowID == id }?.kind == .present(.iconOnly))

        // 第二拍：权限恢复了。同一窗口、同一替身，内容换回截图。
        let frame = Self.frame()
        capture.succeed(id, with: frame)
        managed.performSnapshotRefreshPass()

        _ = await Self.waitFor(in: log) { Self.presentedFrame(in: $0) != nil }
        let restored = try #require(Self.presentedFrame(in: log))
        guard case .present(.snapshot(let screenshot)) = restored.kind, let screenshot else {
            Issue.record("the stand-in did not come back as a snapshot")
            return
        }
        #expect(restored.windowID == id)
        #expect(screenshot.data == frame.data, "the restored proxy shows a real frame, not the empty one")
        let outcomes = log.captures.map(\.outcome)
        #expect(outcomes.last == .ok, "the last pass is the one that succeeded")
        #expect(outcomes.contains(.failed(.permissionDenied)), "the earlier pass recorded the missing permission")
    }
}
