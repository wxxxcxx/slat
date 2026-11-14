import Testing
import Foundation
import SpoolOS
@testable import SpoolCore
import SpoolSettings

/// 截图能力 port：断言"后台 worker 拍到的一帧怎么变成替身上的内容"。
///
/// 旧的截图调用把"拍到了"与"没有权限"折成同一个 `nil`，于是引擎没法区分"这一拍先跳过"与"用户没
/// 授权"。这条 port 用 `throws` 把两者分开，三种结果于是各自有可断言的去向。
///
/// Tracing:
/// - `Sources/SpoolOS/OS/Capture.swift` — 协议与两个失败原因。
/// - `Sources/SpoolOS/OS/SystemCapture.swift` — 唯一调用 ScreenCaptureKit 的地方。
/// - `Sources/SpoolCore/Worker/OffscreenSnapshotWorker.swift` — 三种结果的去向。
/// - `Sources/SpoolCore/Floating/ManagedWindows.swift` — 缺权限时再呈现一次纯图标。
/// - `.scratch/architecture-reset/issues/05-screen-capture-kit.md` — 测试一节。
@Suite("Screen capture stand-in content")
struct ScreenCaptureTests {

    // MARK: - Fixture

    private static let config = LayoutConfig(
        padding: LayoutPadding(all: 12),
        gap: 12,
        snapshotRefreshIntervalMs: 20
    )

    /// 一帧假截图。内容无所谓：断言只关心"有没有帧"，以及替身呈现的是不是它。
    private static func frame() -> WindowScreenshot {
        WindowScreenshot(data: Data([0x89, 0x50, 0x4E, 0x47, 0x01]), pixelWidth: 1600, pixelHeight: 1200)
    }

    /// 一个最小尺寸比容器大的窗口：容器装不下它，必然降级成代理。
    private static func tooBigWindow(_ id: WindowID, frame: Rect) -> ScenarioWindow {
        SharedFixtures.window(
            id,
            frame: frame,
            title: "Synthetic",
            limits: WindowLimits(minWidth: 1500, minHeight: 1200)
        )
    }

    /// 等日志满足条件。
    ///
    /// 后台 worker 使用真实 `DispatchSourceTimer`；这里短暂让出主 actor 与时钟，
    /// 让定时的截图 pass 有机会执行，同时把最坏等待限制在约两秒。
    @MainActor
    private static func waitFor(
        in log: OrderedEventLog,
        upTo spins: Int = 2_000,
        _ match: (OrderedEventLog) -> Bool
    ) async -> Bool {
        for _ in 0..<spins {
            if match(log) { return true }
            await Task.yield()
            try? await Task.sleep(for: .milliseconds(1))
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

    // MARK: - Successful capture

    @Test("a successful capture presents the frame on the blur snapshot proxy")
    @MainActor
    func successfulCapturePresentsFrameOnProxy() async throws {
        let id: WindowID = 5_500_001
        let window = Self.tooBigWindow(id, frame: Rect(x: 0, y: 0, width: 1600, height: 1200))
        let scenario = CoordinatorScenario(
            windows: [window],
            treeWindowIDs: [id]
        )

        let frame = Self.frame()
        scenario.capture.succeed(id, with: frame)
        scenario.layout()

        // 布局那一刻还没有帧，先呈现一次不带帧的截图替身。
        #expect(scenario.log.standIns.contains { $0.kind == .present(.snapshot(nil)) })

        _ = await Self.waitFor(in: scenario.log) { $0.captures.contains { $0.windowID == id } }
        let captured = try #require(scenario.log.captures.last)
        #expect(captured.windowID == id)
        #expect(captured.outcome == .ok, "the port reports a success, not a silent nil")

        _ = await Self.waitFor(in: scenario.log) { Self.presentedFrame(in: $0) != nil }
        let last = try #require(Self.presentedFrame(in: scenario.log))
        guard case .present(.snapshot(let screenshot)) = last.kind, let screenshot else {
            Issue.record("the stand-in was not presented with a frame")
            return
        }
        #expect(last.windowID == id)
        #expect(screenshot.data == frame.data, "the stand-in shows the frame the port returned")
        #expect(scenario.standIns.presented[id] != nil)
    }

    // MARK: - Missing permission

    @Test("a capture without screen recording permission degrades the proxy to icon-only")
    @MainActor
    func permissionDeniedDegradesProxyToIconOnly() async throws {
        let id: WindowID = 5_500_002
        let window = Self.tooBigWindow(id, frame: Rect(x: 0, y: 0, width: 1600, height: 1200))
        let scenario = CoordinatorScenario(
            windows: [window],
            treeWindowIDs: [id]
        )

        scenario.capture.fail(id, with: .permissionDenied)
        scenario.layout()

        _ = await Self.waitFor(in: scenario.log) {
            $0.standIns.contains { event in
                event.windowID == id && event.kind == .present(.iconOnly)
            }
        }
        let degraded = try #require(scenario.log.standIns.last { $0.windowID == id })
        #expect(degraded.kind == .present(.iconOnly), "a proxy that cannot be captured shows its icon instead")
        #expect(degraded.frame != nil, "the degradation keeps the rect the stand-in already occupies")

        let failures = scenario.log.diagnostics.filter { $0.level == .error }
        let reported = try #require(failures.first)
        #expect(reported.message.contains("缺屏幕录制权限"), "the diagnostic names the cause the user must fix")
        #expect(reported.fields["window"] == "\(id.rawValue)")
    }

    // MARK: - Permission restored

    @Test("a proxy degraded by a missing permission comes back as a snapshot once it is granted")
    @MainActor
    func grantedPermissionRestoresSnapshotProxy() async throws {
        let id: WindowID = 5_500_003
        let window = Self.tooBigWindow(id, frame: Rect(x: 0, y: 0, width: 1600, height: 1200))
        let scenario = CoordinatorScenario(
            config: Self.config,
            windows: [window],
            treeWindowIDs: [id]
        )

        // 注册那一刻 worker 会自己先拍一次：缺权限，替身降级成纯图标。
        scenario.capture.fail(id, with: .permissionDenied)
        scenario.layout()

        _ = await Self.waitFor(in: scenario.log) {
            $0.standIns.contains { event in
                event.windowID == id && event.kind == .present(.iconOnly)
            }
        }
        #expect(scenario.log.standIns.last { $0.windowID == id }?.kind == .present(.iconOnly))

        // 权限恢复后，协调器启动的截图轮询把同一窗口、同一替身的内容换回截图。
        let frame = Self.frame()
        scenario.capture.succeed(id, with: frame)
        scenario.coordinator.start()
        defer { _ = scenario.coordinator.stop() }

        _ = await Self.waitFor(in: scenario.log) { Self.presentedFrame(in: $0) != nil }
        let restored = try #require(Self.presentedFrame(in: scenario.log))
        guard case .present(.snapshot(let screenshot)) = restored.kind, let screenshot else {
            Issue.record("the stand-in did not come back as a snapshot")
            return
        }
        #expect(restored.windowID == id)
        #expect(screenshot.data == frame.data, "the restored proxy shows a real frame, not the empty one")
        let outcomes = scenario.log.captures.map(\.outcome)
        #expect(outcomes.last == .ok, "the last pass is the one that succeeded")
        #expect(outcomes.contains(.failed(.permissionDenied)), "the earlier pass recorded the missing permission")
    }
}
