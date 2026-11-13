import Testing
import Foundation
import SpoolOS
@testable import SpoolCore
import SpoolSettings

/// 替身呈现 port：断言"这一趟布局对某个窗口立了什么替身、摆在哪个矩形、按什么顺序"。
///
/// 四态判定本身是纯函数，已有它自己的测试；这里测的是它的结果怎么传到引擎之外——经一条 port，
/// 而不是直接 new 一个窗口子类。次序不变量（先盖后移）第一次成为可断言的事实，而不是注释里的约定。
///
/// Tracing:
/// - `Sources/SpoolCore/UI/StandInPresenter.swift` — 协议与两个内容取值。
/// - `Sources/SpoolCore/UI/SystemStandInPresenter.swift` — 唯一 new 替身窗口的地方。
/// - `Sources/SpoolCore/Layout/LayoutApplier.swift` — 两个代理分支只经 port 表达呈现。
/// - `.scratch/architecture-reset/issues/04-standin-presenter.md` — 测试一节。
@Suite("Stand-in presentation order")
struct StandInPresenterTests {

    // MARK: - Fixture

    /// 一个最小尺寸比容器大的窗口：容器装不下它，必然降级成代理。
    private static func tooBigWindow(_ id: WindowID, frame: Rect) -> (LiveWindow, WindowLimits) {
        SharedFixtures.window(
            id,
            frame: frame,
            title: "Synthetic",
            limits: WindowLimits(minWidth: 1500, minHeight: 1200)
        )
    }

    /// 一个能被容器装下的窗口。
    private static func fittingWindow(_ id: WindowID, frame: Rect) -> (LiveWindow, WindowLimits) {
        SharedFixtures.window(
            id,
            frame: frame,
            title: "Synthetic",
            limits: WindowLimits(minWidth: 100, minHeight: 100)
        )
    }

    // MARK: - Snapshot proxy

    @Test("a blur snapshot proxy presents a snapshot at the container rect")
    @MainActor
    func blurSnapshotProxyPresentsSnapshotAtContainerRect() throws {
        let id: WindowID = 5_400_001
        let (live, limits) = Self.tooBigWindow(id, frame: Rect(x: 0, y: 0, width: 1600, height: 1200))
        let scenario = CoordinatorScenario(
            windows: [(live, limits)],
            treeWindowIDs: [id]
        )

        let layouts = scenario.tree.computeLayout(in: scenario.screen)
        let containerRect = try #require(layouts[scenario.tree.allLeaves()[0].node.id])

        scenario.layout()

        let presented = try #require(scenario.log.standIns.first)
        #expect(presented.windowID == id)
        #expect(presented.frame == containerRect, "the stand-in covers the container rect, not the parking rect")
        #expect(presented.kind == .present(.snapshot(nil)), "no frame has been captured yet, so the content is a snapshot without one")
    }

    // MARK: - Icon-only proxy

    @Test("a container below the icon-only threshold presents an icon-only stand-in")
    @MainActor
    func iconOnlyProxyPresentsIconOnly() throws {
        let id: WindowID = 5_400_002
        // 容器比 `iconOnlyThreshold` 窄：四态降级到纯图标。
        let tinyScreen = Rect(x: 0, y: 0, width: 180, height: 140)
        let tinyConfig = LayoutConfig(padding: .zero, gap: 0)
        let (live, limits) = Self.tooBigWindow(id, frame: Rect(x: 0, y: 0, width: 1600, height: 1200))
        let scenario = CoordinatorScenario(
            screen: tinyScreen,
            config: tinyConfig,
            windows: [(live, limits)],
            treeWindowIDs: [id]
        )

        scenario.layout()

        let presented = try #require(scenario.log.standIns.first)
        #expect(presented.kind == .present(.iconOnly))
        #expect(presented.frame == tinyScreen)
    }

    // MARK: - Returning to a fitting window

    @Test("a window that fits again dismisses its stand-in exactly once")
    @MainActor
    func returningToFittingStateDismissesOnce() throws {
        let id: WindowID = 5_400_003
        let (bigLive, bigLimits) = Self.tooBigWindow(id, frame: Rect(x: 0, y: 0, width: 1600, height: 1200))
        let (fittingLive, fittingLimits) = Self.fittingWindow(
            id,
            frame: Rect(x: 0, y: 0, width: 800, height: 600)
        )
        let scenario = CoordinatorScenario(
            windows: [(bigLive, bigLimits)],
            treeWindowIDs: [id]
        )

        // 第一趟：装不下，立替身。
        scenario.layout()
        #expect(scenario.log.standIns.contains { $0.kind == .present(.snapshot(nil)) })

        // 第二趟：窗口自己缩小了，容器装得下。桌面读数换成能装下的限制。
        scenario.desktop.insert(fittingLive, limits: fittingLimits)

        scenario.layout()
        scenario.layout()

        let dismissals = scenario.log.standIns.filter { $0.kind == .dismiss }
        #expect(dismissals.count == 1, "exactly one dismiss, including after another unchanged pass")
        #expect(dismissals[0].windowID == id)
        #expect(scenario.standIns.presented[id] == nil)
    }

    // MARK: - Cover before parking

    @Test("the stand-in is presented before the real window is parked")
    @MainActor
    func presentPrecedesRealWindowPark() throws {
        let id: WindowID = 5_400_004
        let (live, limits) = Self.tooBigWindow(id, frame: Rect(x: 0, y: 0, width: 1600, height: 1200))
        let scenario = CoordinatorScenario(
            windows: [(live, limits)],
            treeWindowIDs: [id]
        )

        scenario.layout()

        let events = scenario.log.events
        let presentIndex = try #require(events.firstIndex { event in
            guard case .standIn(let standIn) = event, standIn.kind == .present(.snapshot(nil)) else { return false }
            return true
        })
        let parkIndex = try #require(events.firstIndex { event in
            guard case .write(let write) = event, write.kind == .park, write.windowID == id else { return false }
            return true
        })

        #expect(presentIndex < parkIndex, "the stand-in must cover the container before the real window leaves it")
    }
}
