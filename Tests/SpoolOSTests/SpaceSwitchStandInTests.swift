import Testing
import Foundation
import SpoolOS
@testable import SpoolCore
import SpoolSettings

/// 切 Space 时替身的命运：旧 Space 的替身必须在**新 Space 布局之前**全部销毁。
///
/// 顺序是这条 bug 的全部内容。旧 Space 的替身留到新 Space，`applyLayout()` 就会把它们当成"已经
/// 立好的替身"继续用——矩形与内容都是按旧 Space 的容器算出来的。所以断言只关心一件事：
/// 同一条替身 port 上的事件次序是 `dismiss` 先、`present` 后，而不是"有没有 dismiss"。
///
/// Tracing:
/// - `Sources/SpoolCore/TilingCoordinator.swift` — `handleSpaceChanged()` 的顺序。
/// - `Sources/SpoolCore/Floating/ManagedWindows.swift` — `discardAllProxies()`。
/// - `.scratch/standin-spaces/issues/01-standin-hidden-from-mission-control.md` — 测试一节。
@Suite("Switching Spaces discards the previous Space's stand-ins")
struct SpaceSwitchStandInTests {

    // MARK: - Fixture

    private static let screen = Rect(x: 0, y: 0, width: 1000, height: 800)
    private static let config = LayoutConfig(padding: LayoutPadding(all: 12), gap: 12)

    private static func display(space: SpaceID) -> DisplayInfo {
        DisplayInfo(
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

    /// 一个最小尺寸远大于容器的窗口：布局必然把它降级成替身，并把它停到离屏。
    private static func tooBigWindow(_ id: WindowID) -> (LiveWindow, WindowLimits) {
        let frame = Rect(x: 0, y: 0, width: 2400, height: 1600)
        let facts = Window(
            id: id,
            pid: 999_001,
            appName: "Synthetic",
            layer: .normal,
            isOnScreen: true,
            snapshot: nil,
            cgBounds: frame
        )
        let live = LiveWindow(
            facts: facts,
            frame: frame,
            title: "Too big",
            subrole: "AXStandardWindow",
            isMovable: true,
            isResizable: true,
            isMinimized: false,
            isFullScreen: false
        )
        return (live, WindowLimits(minWidth: 1200, minHeight: 900))
    }

    // MARK: - 1. 切 Space 之后，新布局的替身是新立的，不是旧的那一个

    @Test("a Space switch dismisses the old stand-in before the new layout presents one")
    @MainActor
    func spaceSwitchDismissesBeforePresenting() {
        let id: WindowID = 5_600_001
        let log = OrderedEventLog()
        let desktop = FakeDesktop(log: log)
        let writer = FakeWindowWriter(log: log, desktop: desktop)
        let presenter = FakeStandInPresenter(log: log)
        let diagnostics = FakeDiagnostics(log: log)

        desktop.setDisplays([Self.display(space: SpaceID(1))])
        let (live, limits) = Self.tooBigWindow(id)
        desktop.insert(live, limits: limits)

        let coordinator = TilingCoordinator(
            config: Self.config,
            desktop: desktop,
            writer: writer,
            diagnostics: diagnostics,
            standIns: presenter
        )

        coordinator.retileAll()

        #expect(log.standIns.map(\.kind) == [.present(.snapshot(nil))], "the old Space stands exactly one stand-in")

        // 系统切到了另一个 Space，窗口的 Space 归属也随之更新。
        desktop.setDisplays([Self.display(space: SpaceID(2))])
        desktop.setSpaces([SpaceID(2)], for: id)
        coordinator.handleSpaceChanged()

        // 次序不变量，逐条对：旧 Space 的替身呈现 → 销毁 → 新 Space 重新呈现。
        // 中间那条一旦缺失或挪到后面，就说明新 Space 的 `applyLayout()` 复用了旧 Space 的替身窗口。
        let kinds = log.standIns.map(\.kind)
        #expect(kinds == [.present(.snapshot(nil)), .dismiss, .present(.snapshot(nil))])
        #expect(log.standIns.last?.windowID == id, "the dismissed stand-in must be the one the old Space showed")
    }

    // MARK: - 2. 切 Space 后，旧 Space 的替身不再立在场上的任何一个

    @Test("a Space switch leaves no stand-in standing once the window is gone")
    @MainActor
    func spaceSwitchLeavesNoStandInBehind() {
        let id: WindowID = 5_600_002
        let log = OrderedEventLog()
        let desktop = FakeDesktop(log: log)
        let writer = FakeWindowWriter(log: log, desktop: desktop)
        let presenter = FakeStandInPresenter(log: log)
        let diagnostics = FakeDiagnostics(log: log)

        desktop.setDisplays([Self.display(space: SpaceID(1))])
        let (live, limits) = Self.tooBigWindow(id)
        desktop.insert(live, limits: limits)

        let coordinator = TilingCoordinator(
            config: Self.config,
            desktop: desktop,
            writer: writer,
            diagnostics: diagnostics,
            standIns: presenter
        )

        coordinator.retileAll()
        #expect(Set(presenter.presented.keys) == [id], "the old Space must show one stand-in")

        // 窗口在新 Space 上不存在了：新树是空的，这一趟只有销毁、没有呈现。
        desktop.close(id)
        desktop.setDisplays([Self.display(space: SpaceID(2))])
        coordinator.handleSpaceChanged()

        #expect(presenter.presented.isEmpty, "no stand-in may survive the Space it belongs to")
        #expect(log.standIns.last?.kind == .dismiss)
    }
}
