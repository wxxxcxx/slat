import Testing
import Foundation
import SpoolOS
@testable import SpoolCore
import SpoolSettings
@testable import SpoolIPC

/// 一次孤儿召回必须把"动了几个、拒了几个"回给调用方。
///
/// 这一组测试站在 `TilingCoordinator.orphanRescue()` 这个公开接缝上，而不是直接测
/// `SafetyRestorer`：用户看到的那句话取决于"引擎计数 + RPC 载荷 + 文案选择"三处的合成，
/// 只测最里面一层就漏掉转发，而那正是这次事故里断掉的那一截。
///
/// Tracing:
/// - `Sources/SpoolCore/Runtime/SafetyRestorer.swift` — `place` 回传成功，`orphanRescue` 计数。
/// - `Sources/SpoolCore/Runtime/RescueSummary.swift` — 文案与退出码的唯一决定处。
/// - `Sources/spool/Server.swift` — rescue 分支的载荷形状。
/// - `.scratch/standin-spaces/issues/04-cli-reports-success-on-failure.md` — 测试一节。
@Suite("Rescue reports how many windows it moved")
struct RescueTests {

    // MARK: - Fixture

    private static let screen = Rect(x: 0, y: 0, width: 1000, height: 800)

    /// 屏外落点：判定条件是 `frame.x >= screenBounds.maxX - 5`，这里给足余量。
    private static let parkedOffscreen = Rect(x: 2000, y: 0, width: 640, height: 480)

    /// 屏内落点：三个判定条件都不成立。
    private static let onScreen = Rect(x: 100, y: 100, width: 600, height: 400)

    private static func window(_ id: WindowID, frame: Rect, title: String) -> (LiveWindow, WindowLimits) {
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
            title: title,
            subrole: "AXStandardWindow",
            isMovable: true,
            isResizable: true,
            isMinimized: false,
            isFullScreen: false
        )
        return (live, WindowLimits(minWidth: 100, minHeight: 100))
    }

    private static func display() -> DisplayInfo {
        let space = SpaceID(1)
        return DisplayInfo(
            id: DisplayID("test"),
            frame: screen,
            visibleFrame: screen,
            menuBarHeight: 0,
            spaces: [space],
            currentSpace: space,
            name: "Test",
            isActive: true
        )
    }

    /// 一整台引擎，只接假读数与假写入：rescuer 的输入全在桌面读数里。
    @MainActor
    private static func coordinator(
        desktop: FakeDesktop,
        writer: FakeWindowWriter,
        diagnostics: FakeDiagnostics
    ) -> TilingCoordinator {
        TilingCoordinator(
            config: LayoutConfig(padding: LayoutPadding(all: 12), gap: 12),
            desktop: desktop,
            writer: writer,
            diagnostics: diagnostics
        )
    }

    // MARK: - 1. 五个屏外窗口全被屏幕拒绝 → 一个都没回来

    @Test("five refused windows report offscreen 5, moved 0, refused 5")
    @MainActor
    func fiveRefusedWindowsReportFiveAttemptsAndNoMoves() {
        let log = OrderedEventLog()
        let desktop = FakeDesktop(log: log)
        let writer = FakeWindowWriter(log: log, desktop: desktop)
        let diagnostics = FakeDiagnostics(log: log)
        desktop.setDisplays([Self.display()])

        let ids: [WindowID] = [5_400_001, 5_400_002, 5_400_003, 5_400_004, 5_400_005]
        for (offset, id) in ids.enumerated() {
            let (live, limits) = Self.window(
                id,
                frame: Self.parkedOffscreen,
                title: "Parked \(offset)"
            )
            desktop.insert(live, limits: limits)
            writer.reject(id)
        }

        let outcome = Self.coordinator(desktop: desktop, writer: writer, diagnostics: diagnostics).orphanRescue()

        #expect(outcome.offscreen == 5, "every parked window must be counted as offscreen")
        #expect(outcome.moved == 0, "no write succeeded, so nothing moved")
        #expect(outcome.refused == 5, "all five writes were refused")
        #expect(outcome.scanned == 5, "five windows were enumerated")
        #expect(outcome.unreadable == 0, "every one of them answered where it is")
    }

    // MARK: - 2. 三个屏外窗口里回来两个，另一个被拒

    @Test("two moved windows and one refusal report offscreen 3, moved 2, refused 1")
    @MainActor
    func twoMovedWindowsAndOneRefusalReportThreeAttempts() {
        let log = OrderedEventLog()
        let desktop = FakeDesktop(log: log)
        let writer = FakeWindowWriter(log: log, desktop: desktop)
        let diagnostics = FakeDiagnostics(log: log)
        desktop.setDisplays([Self.display()])

        let parked: [WindowID] = [5_400_011, 5_400_012, 5_400_013]
        for id in parked {
            let (live, limits) = Self.window(id, frame: Self.parkedOffscreen, title: "Parked \(id.rawValue)")
            desktop.insert(live, limits: limits)
        }
        // 屏内那个窗口不该进 `offscreen`：它本来就在用户眼前，没有"尝试召回"这回事。
        let (inPlace, inPlaceLimits) = Self.window(5_400_014, frame: Self.onScreen, title: "In place")
        desktop.insert(inPlace, limits: inPlaceLimits)

        writer.reject(5_400_012)

        let outcome = Self.coordinator(desktop: desktop, writer: writer, diagnostics: diagnostics).orphanRescue()

        #expect(outcome.offscreen == 3, "only the three offscreen windows were counted for rescue")
        #expect(outcome.moved == 2, "the two windows the system accepted really moved")
        #expect(outcome.refused == 1, "the one refused write must be counted, not swallowed")
        #expect(outcome.scanned == 4, "all four windows, the in-place one included, were enumerated")
        #expect(outcome.unreadable == 0, "every one of them answered where it is")
    }

    // MARK: - 3. 屏外窗口存在但 frame 读不到 → 不是"无事可做"

    @Test("a window whose frame cannot be read is a failure, not nothing to rescue")
    @MainActor
    func unreadableWindowIsNotNothingToRescue() {
        let log = OrderedEventLog()
        let desktop = FakeDesktop(log: log)
        let writer = FakeWindowWriter(log: log, desktop: desktop)
        let diagnostics = FakeDiagnostics(log: log)
        desktop.setDisplays([Self.display()])

        let id: WindowID = 5_400_021
        let (live, limits) = Self.window(id, frame: Self.parkedOffscreen, title: "Parked but unreadable")
        desktop.insert(live, limits: limits)
        // 窗口在（它就是上次异常中止留下的那一个），但 AX 答不出它在哪：这正是召回失败的那种状态。
        desktop.makeFrameUnreadable(id)

        let outcome = Self.coordinator(desktop: desktop, writer: writer, diagnostics: diagnostics).orphanRescue()

        #expect(outcome.scanned == 1, "the window was enumerated, so the rescue knew one was there")
        #expect(outcome.offscreen == 0, "we cannot call it offscreen: nothing says where it is")
        #expect(outcome.unreadable == 1, "its position could not be read")
        #expect(log.writes.isEmpty, "nothing was written for a window whose position cannot be read")

        let summary = RescueSummary.describe(
            scanned: outcome.scanned,
            offscreen: outcome.offscreen,
            moved: outcome.moved,
            unreadable: outcome.unreadable
        )
        #expect(summary.isFailure == true, "an unreadable window must not be reported as success")
        #expect(!summary.message.contains("Nothing to rescue"), "there is something to rescue, we just cannot see it")
        #expect(summary.message.contains("1 of 1"), "the failure line must say how many of how many were unreadable")
        #expect(summary.message.hasPrefix("⚠️"), "a rescue it could not verify is a warning, not a ✅")
    }

    // MARK: - 4. 真的没有屏外窗口 → 仍然是"无事可做"

    @Test("windows that all read and all sit on screen still report nothing to rescue")
    @MainActor
    func readableOnScreenWindowsAreNothingToRescue() {
        let log = OrderedEventLog()
        let desktop = FakeDesktop(log: log)
        let writer = FakeWindowWriter(log: log, desktop: desktop)
        let diagnostics = FakeDiagnostics(log: log)
        desktop.setDisplays([Self.display()])

        // 这一条是上一条的对照组：同样 `offscreen == 0`，但每个窗口都答得出自己在屏内，
        // 所以"无事可做"才是诚实的结论，命令也不许退出非零。
        for id in [WindowID(5_400_031), WindowID(5_400_032)] {
            let (live, limits) = Self.window(id, frame: Self.onScreen, title: "In place \(id.rawValue)")
            desktop.insert(live, limits: limits)
        }

        let outcome = Self.coordinator(desktop: desktop, writer: writer, diagnostics: diagnostics).orphanRescue()

        #expect(outcome.scanned == 2, "both windows were enumerated")
        #expect(outcome.offscreen == 0, "both are on screen")
        #expect(outcome.unreadable == 0, "both answered where they are")
        #expect(log.writes.isEmpty, "an on-screen window must not be moved")

        let summary = RescueSummary.describe(
            scanned: outcome.scanned,
            offscreen: outcome.offscreen,
            moved: outcome.moved,
            unreadable: outcome.unreadable
        )
        #expect(summary.isFailure == false, "nothing to rescue is not a failure")
        #expect(summary.message.contains("Nothing to rescue"), "the empty case must say so explicitly")
    }

    // MARK: - 5. 命令行文案：只有"看清了、且没被拒"时才许说成功

    @Test("the CLI only says success when no write was refused")
    func summarySaysSuccessOnlyWhenNothingWasRefused() {
        // 成功：四个里回来四个。
        let rescued = RescueSummary.describe(scanned: 4, offscreen: 4, moved: 4, unreadable: 0)
        #expect(rescued.isFailure == false, "a clean rescue is not a failure")
        #expect(rescued.message.contains("4"), "the success line must say how many windows came back")
        #expect(rescued.message.hasPrefix("✅"), "success keeps the ✅ the CLI used for good news")

        // 部分失败：四个里回来三个。这一句不许出现"Rescued all"那样的全量口吻。
        let partial = RescueSummary.describe(scanned: 4, offscreen: 4, moved: 3, unreadable: 0)
        #expect(partial.isFailure == true, "one refused write must exit non-zero")
        #expect(partial.message.contains("3 of 4"), "the failure line must say moved of offscreen")
        #expect(partial.message.contains("1 refused"), "the failure line must say how many were refused")
        #expect(partial.message.hasPrefix("⚠️"), "a partial rescue is a warning, not a ✅")
        #expect(!partial.message.contains("Rescued all"), "a partial rescue must never claim it rescued all")

        // 读不到：一个位置都没拿到。这正是原先被说成"无事可做"的那种坏状态。
        let unverified = RescueSummary.describe(scanned: 3, offscreen: 0, moved: 0, unreadable: 3)
        #expect(unverified.isFailure == true, "a rescue that could not look must exit non-zero")
        #expect(!unverified.message.contains("Nothing to rescue"), "not seeing a window is not the same as there being none")
        #expect(unverified.message.contains("3 of 3"), "the failure line must say how many of how many were unreadable")

        // 无事可做：所有窗口都读得到，且都在屏内。命令成功，但也不该说"召回了 N 个"。
        let nothing = RescueSummary.describe(scanned: 2, offscreen: 0, moved: 0, unreadable: 0)
        #expect(nothing.isFailure == false, "nothing to rescue is not a failure")
        #expect(nothing.message.contains("Nothing to rescue"), "the empty case must say so explicitly")
    }

    // MARK: - 6. 载荷往返：计数必须是数字，不能被压成字符串

    @Test("a rescue payload carries its counts as numbers through a real socket")
    func rescuePayloadCarriesCountsAsNumbers() throws {
        // 起一个真实临时套接字：这一条要证明的是"线上真的没被压成字符串"，纯内存构造证明不了。
        let testSocket = "/tmp/spool_unit_test_\(UUID().uuidString.prefix(8)).sock"
        let server = IPCServer(socketPath: testSocket)

        server.onRPCRequest = { request in
            RPCResponse.ok(id: request.id, data: .object([
                "status": .string("rescued"),
                "scanned": .number(5),
                "offscreen": .number(5),
                "moved": .number(4),
                "unreadable": .number(0),
            ]))
        }
        try server.start()
        defer { server.stop() }
        usleep(40_000)

        let response = try IPCClient.send(request: RPCRequest(method: "rescue"), socketPath: testSocket)
        #expect(response.success == true)
        #expect(response.data?["unreadable"]?.doubleValue == 0, "unreadable must arrive as a number")
        #expect(response.data?["unreadable"]?.stringValue == nil, "unreadable must not degrade to a string")
        #expect(response.data?["scanned"]?.doubleValue == 5)
        #expect(response.data?["offscreen"]?.doubleValue == 5)
        #expect(response.data?["moved"]?.doubleValue == 4)
        #expect(response.data?["status"]?.stringValue == "rescued", "the status word stays a string")
    }
}
