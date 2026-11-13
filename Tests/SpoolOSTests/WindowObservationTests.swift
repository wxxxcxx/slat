import Testing
import Foundation
import SpoolOS
import SpoolSettings
@testable import SpoolCore

/// 窗口事实变化到脏标记这一段：一条事实到达就置脏，重复到达只置一次；观察建立失败要留证据并重试。
///
/// Tracing:
/// - `Sources/SpoolOS/WindowManager/WindowObservation.swift` — `WindowFactChange`（窗口级事实）、
///   `WindowObserving`（`onChange` / `start` / `stop` / `observeApplications`）。
/// - `Sources/SpoolCore/TilingCoordinator.swift` — `observer.onChange` 只置脏；`observeManagedApplications`
///   把建立失败报成 `error`。
/// - `.scratch/standin-spaces/issues/07-event-driven-reconciliation.md` — 测试一节第 8–10 条。
///
/// 假实现的价值在于它不碰真 AX：一条事实什么时候到达、哪个 pid 建立失败，都由测试点名。
@Suite("Window facts mark the layout dirty")
struct WindowObservationTests {

    // MARK: - Fixtures

    /// 假的观察 port：记住 `onChange`，让测试点名推一条事实进来。
    ///
    /// `failingPIDs` 里的应用每一轮都失败，而返回值只含**这一轮新失败**的那些——这是
    /// `WindowObserving.observeApplications` 声明的契约（去重放在知道"试过几次"的那一侧），
    /// 假实现照契约来，才能验协调器没有第二份去重。
    @MainActor
    private final class FakeObserver: WindowObserving {

        var onChange: ((WindowFactChange) -> Void)?

        /// 每一次 `observeApplications` 收到的 pid，按调用顺序。第 10 条靠它数重试。
        private(set) var observedCalls: [[ProcessID]] = []

        /// 这一轮要失败的应用。
        var failingPIDs: Set<ProcessID> = []

        /// 已经在失败中的应用：只报一次，与生产实现一致。
        private var reportedFailures: Set<ProcessID> = []

        private(set) var starts = 0
        private(set) var stops = 0

        func start() {
            starts += 1
        }

        func stop() {
            stops += 1
        }

        func observeApplications(_ pids: [ProcessID]) -> [WindowObservationFailure] {
            observedCalls.append(pids)

            for pid in pids where !failingPIDs.contains(pid) {
                reportedFailures.remove(pid)
            }

            var failures: [WindowObservationFailure] = []
            for pid in pids where failingPIDs.contains(pid) {
                if reportedFailures.insert(pid).inserted {
                    failures.append(WindowObservationFailure(pid: pid, reason: "synthetic failure"))
                }
            }
            return failures
        }

        /// 推一条事实进来，就像 AX 通知刚到达。
        func deliver(_ change: WindowFactChange) {
            onChange?(change)
        }
    }

    private static let config = LayoutConfig(padding: LayoutPadding(all: 12), gap: 12)

    private static let screen = Rect(x: 0, y: 0, width: 1000, height: 800)

    private static func window(_ id: WindowID, pid: ProcessID) -> LiveWindow {
        let facts = Window(
            id: id,
            pid: pid,
            appName: "Synthetic",
            layer: .normal,
            isOnScreen: true,
            snapshot: nil,
            cgBounds: screen
        )
        return LiveWindow(
            facts: facts,
            frame: screen,
            title: "Synthetic",
            subrole: "AXStandardWindow",
            isMovable: true,
            isResizable: true,
            isMinimized: false,
            isFullScreen: false
        )
    }

    /// 装配一个整引擎：假桌面里有一个窗口，观察 port 是假的。
    @MainActor
    private static func makeCoordinator(
        log: OrderedEventLog,
        windowID: WindowID,
        pid: ProcessID
    ) -> (TilingCoordinator, FakeObserver, FakeDesktop) {
        let desktop = FakeDesktop(log: log)
        let writer = FakeWindowWriter(log: log, desktop: desktop)
        let observer = FakeObserver()

        desktop.setDisplays([
            DisplayInfo(
                id: DisplayID("main"),
                frame: screen,
                visibleFrame: screen,
                menuBarHeight: 0,
                spaces: [SpaceID(1)],
                currentSpace: SpaceID(1),
                name: "main",
                isActive: true
            )
        ])
        desktop.insert(window(windowID, pid: pid))

        let coordinator = TilingCoordinator(
            config: config,
            desktop: desktop,
            writer: writer,
            diagnostics: FakeDiagnostics(log: log),
            observer: observer
        )
        return (coordinator, observer, desktop)
    }

    // MARK: - 8 三个事实到达各自置脏

    /// 四种事实到达都置脏。这里逐个推一条，每条之后跑一趟节拍，看布局真的被要求跑过。
    @Test("each window fact change marks the layout dirty")
    @MainActor
    func eachFactMarksTheLayoutDirty() {
        let log = OrderedEventLog()
        let id: WindowID = 5_700_001
        let (coordinator, observer, _) = Self.makeCoordinator(log: log, windowID: id, pid: 9_001)

        let changes: [WindowFactChange] = [
            .appeared(id),
            .moved(id),
            .resized(id),
            .minimized(id),
            .restored(id),
            .vanished(id),
        ]

        for change in changes {
            let before = log.reads.count
            observer.deliver(change)

            // 事件只置脏，不直接跑：推事实这一刻不该有任何读数。
            #expect(log.reads.count == before, "a fact change must only set the mark, never run the pass inline")

            // 下一趟节拍才跑，而且跑的就是真对账（会枚举窗口）。
            coordinator.scheduler.flushIfNeeded()
            #expect(log.reads.count > before, "the tick after a fact change must run the pass for \(change)")
        }
    }

    // MARK: - 9 同一条事实连发三次只跑一趟

    @Test("three identical facts behind one flush run the pass once")
    @MainActor
    func repeatedFactsAreIdempotent() {
        let log = OrderedEventLog()
        let id: WindowID = 5_700_002
        let (coordinator, observer, _) = Self.makeCoordinator(log: log, windowID: id, pid: 9_002)

        observer.deliver(.moved(id))
        observer.deliver(.moved(id))
        observer.deliver(.moved(id))

        let before = log.reads.count
        coordinator.scheduler.flushIfNeeded()
        let afterFirst = log.reads.count
        #expect(afterFirst > before, "the flush after three marks must run the pass")

        // 标记是一趟一个布尔事实：清掉之后紧接着再查，不会再跑一趟。
        coordinator.scheduler.flushIfNeeded()
        #expect(log.reads.count == afterFirst, "three marks are three signals for one pass, not three passes")
    }

    // MARK: - 10 建立失败要留证据，且下一趟重试

    /// 建立失败的表现是"那个应用的窗口被挪走后永远不纠正，且完全无声"，所以两件事都要钉：
    /// 一条 `error` 留证据，以及下一趟对账真的又试了一次。
    @Test("a failed observation reports one error and is retried on the next flush")
    @MainActor
    func failedObservationIsReportedAndRetried() {
        let log = OrderedEventLog()
        let id: WindowID = 5_700_003
        let pid = ProcessID(9_003)
        let (coordinator, observer, _) = Self.makeCoordinator(log: log, windowID: id, pid: pid)

        observer.failingPIDs = [pid]

        // 没有事件也要跑一趟：`start()` 之后起始状态就是脏的，第一趟要把窗口摆上去。
        coordinator.scheduler.setNeedsLayout()
        coordinator.scheduler.flushIfNeeded()
        let errors = log.diagnostics.filter { $0.level == .error }
        #expect(errors.count == 1, "a failed observation must leave one error, not silence")
        #expect(errors.first?.fields["pid"] == "\(pid.rawValue)")
        #expect(errors.first?.fields["reason"] != nil, "the report must say why it failed")

        // 这一趟确实试过那个 pid，而重试会再试一次。
        #expect(observer.observedCalls.count == 1)
        #expect(observer.observedCalls.first?.contains(pid) == true, "the pid comes from the reconcile pass, not a second enumeration")

        // 下一趟对账（由下一条事件置脏）必须再试一次这个应用。
        coordinator.scheduler.setNeedsLayout()
        coordinator.scheduler.flushIfNeeded()
        #expect(observer.observedCalls.count == 2, "the next flush must try the observation again")
        #expect(
            log.diagnostics.filter { $0.level == .error }.count == 1,
            "a still-failing application must not add one error per flush"
        )

        // 恢复之后不再报，也不再失败。
        observer.failingPIDs = []
        coordinator.scheduler.setNeedsLayout()
        coordinator.scheduler.flushIfNeeded()
        #expect(log.diagnostics.filter { $0.level == .error }.count == 1, "recovery is the default state and reports nothing")
    }

    // MARK: - 事实类型的完整取值

    /// 窗口级事实覆盖出现、移动、改尺寸、最小化、还原与消失。`kAXFocusedWindowChanged` 不在这里，
    /// 是有意的：它报的是"这个应用的前台窗口变了"，属于应用的属性，不是窗口的属性。
    @Test("a window fact change has all six window-level cases")
    func windowFactChangeHasSixCases() {
        let id: WindowID = 5_700_004
        let all: [WindowFactChange] = [
            .appeared(id),
            .moved(id),
            .resized(id),
            .minimized(id),
            .restored(id),
            .vanished(id),
        ]
        #expect(Set(all.map { "\($0)" }).count == 6)
        #expect(WindowFactChange.moved(id) != WindowFactChange.resized(id), "a move is not a resize")
        #expect(WindowFactChange.minimized(id) != WindowFactChange.restored(id), "minimize and restore are distinct facts")
    }
}
