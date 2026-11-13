import Testing
import Foundation
import SpoolOS
@testable import SpoolCore

/// "事件只置脏，定时器只查标记，脏了才跑"的三条规则，逐条钉住。
///
/// Tracing:
/// - `Sources/SpoolCore/Runtime/LayoutScheduler.swift` — `setNeedsLayout()` / `flushIfNeeded()` /
///   `setGate(_:open:)` / `start()` / `stop()`。
/// - `Sources/SpoolCore/TilingCoordinator.swift` — 装配点：两个闸门来自 `FloatingGeometryCommands`
///   与 `DragToSwap`，事件经 `SystemEventSources.onChange` 与 `WindowObserving.onChange` 置脏。
/// - `.scratch/standin-spaces/issues/07-event-driven-reconciliation.md` — 目标、设计与测试一节。
///
/// 定时器用注入的 `TickSchedule` 而不是真 `Timer`：第 7 条要证明"每 0.3 秒真的调了一次
/// `flushIfNeeded()`"，真定时器只能靠等，而等待既慢又不稳。
///
/// 这个文件不碰桌面：`flush` 是一个记数闭包，闸门与脏标记都是纯状态。
@Suite("Layout scheduler flushes only when dirty and ungated")
struct LayoutSchedulerTests {

    // MARK: - Fixtures

    /// 记录 `fire` 闭包，并让测试手动拨表。
    ///
    /// 它记下注册时拿到的间隔：第 7 条要的是"0.3 秒"，而 0.3 这个数只由调度器决定，不在测试里写。
    @MainActor
    private final class FakeSchedule: TickSchedule {

        private(set) var intervals: [TimeInterval] = []
        private(set) var cancels = 0
        fileprivate var fire: (@MainActor () -> Void)?

        func schedule(every interval: TimeInterval, _ fire: @escaping @MainActor () -> Void) -> any ScheduledTick {
            intervals.append(interval)
            self.fire = fire
            return Cancellation { [weak self] in
                self?.cancels += 1
            }
        }

        /// 走一趟节拍，就像定时器刚响过。
        fileprivate func tick() {
            fire?()
        }
    }

    private final class Cancellation: ScheduledTick {

        private let onCancel: () -> Void

        init(onCancel: @escaping () -> Void) {
            self.onCancel = onCancel
        }

        func cancel() {
            onCancel()
        }
    }

    /// 记下一趟 flush 里发生的事，顺便能在"执行期间"再置脏。
    @MainActor
    private final class FlushRecorder {

        private(set) var flushes = 0

        /// 每次 flush 被调用时执行，用来模拟"跑的过程中又来了一个事件"。
        var duringFlush: (@MainActor () -> Void)?

        func flush() {
            flushes += 1
            duringFlush?()
        }
    }

    @MainActor
    private static func makeScheduler() -> (LayoutScheduler, FakeSchedule, FlushRecorder) {
        let schedule = FakeSchedule()
        let recorder = FlushRecorder()
        let scheduler = LayoutScheduler(interval: 0.3, schedule: schedule) {
            recorder.flush()
        }
        return (scheduler, schedule, recorder)
    }

    // MARK: - 1–4 脏 × 闸门的四组合

    @Test("dirty with every gate open runs one flush and clears the mark")
    @MainActor
    func dirtyAndOpenFlushes() {
        let (scheduler, _, recorder) = Self.makeScheduler()

        scheduler.setNeedsLayout()
        scheduler.flushIfNeeded()
        #expect(recorder.flushes == 1)

        // 标记被清掉：紧接着再查一趟不该再跑。
        scheduler.flushIfNeeded()
        #expect(recorder.flushes == 1, "a flushed mark must be cleared, or every tick would run the pass")
    }

    @Test("dirty with a closed gate runs nothing and keeps the mark")
    @MainActor
    func dirtyAndGatedKeepsTheMark() {
        let (scheduler, _, recorder) = Self.makeScheduler()

        scheduler.setGate(.settling, open: false)
        scheduler.setNeedsLayout()

        scheduler.flushIfNeeded()
        #expect(recorder.flushes == 0, "a closed gate must keep the pass from running")

        // 闸门打开之后，那一趟仍然欠着——这就是"标记被保留"的全部意义。
        scheduler.setGate(.settling, open: true)
        scheduler.flushIfNeeded()
        #expect(recorder.flushes == 1, "the mark must survive the closed gate and run once it opens")
    }

    @Test("clean with every gate open runs nothing")
    @MainActor
    func cleanAndOpenDoesNothing() {
        let (scheduler, _, recorder) = Self.makeScheduler()

        scheduler.flushIfNeeded()
        #expect(recorder.flushes == 0, "no event and no dirty mark means nothing to do")
    }

    @Test("clean with a closed gate runs nothing")
    @MainActor
    func cleanAndGatedDoesNothing() {
        let (scheduler, _, recorder) = Self.makeScheduler()

        scheduler.setGate(.dragging, open: false)
        scheduler.setGate(.settling, open: false)

        scheduler.flushIfNeeded()
        #expect(recorder.flushes == 0)
    }

    // MARK: - 5 闸门关着时的多次置脏合并成一趟

    @Test("three marks behind a closed gate run exactly one pass once it opens")
    @MainActor
    func marksBehindAClosedGateCoalesce() {
        let (scheduler, _, recorder) = Self.makeScheduler()

        scheduler.setGate(.dragging, open: false)
        scheduler.setNeedsLayout()
        scheduler.setNeedsLayout()
        scheduler.setNeedsLayout()

        scheduler.flushIfNeeded()
        #expect(recorder.flushes == 0)

        scheduler.setGate(.dragging, open: true)
        scheduler.flushIfNeeded()
        scheduler.flushIfNeeded()
        #expect(recorder.flushes == 1, "the dirty mark is one boolean: three events are one pass, not three")
    }

    /// 两个闸门里任意一个关着都不跑，两个都开了才跑。逐个关掉再打开，确认没有"只认其中一个"的写法。
    @Test("either gate alone keeps the pass from running")
    @MainActor
    func eitherGateBlocks() {
        let (scheduler, _, recorder) = Self.makeScheduler()

        scheduler.setNeedsLayout()
        scheduler.setGate(.settling, open: false)
        scheduler.flushIfNeeded()
        #expect(recorder.flushes == 0, "the settle gate alone must hold the pass")

        scheduler.setGate(.settling, open: true)
        scheduler.setGate(.dragging, open: false)
        scheduler.flushIfNeeded()
        #expect(recorder.flushes == 0, "the drag gate alone must hold the pass")

        scheduler.setGate(.dragging, open: true)
        scheduler.flushIfNeeded()
        #expect(recorder.flushes == 1)
    }

    // MARK: - Manual Reconcile request

    @Test("a clean manual request still runs, while a disabled request leaves no dirty mark")
    @MainActor
    func manualRequestOutcomes() {
        let (scheduler, _, recorder) = Self.makeScheduler()

        #expect(scheduler.requestReconcile(isTilingEnabled: true) == .ran)
        #expect(recorder.flushes == 1, "manual reconcile cannot be just flushIfNeeded: clean still runs")

        #expect(scheduler.requestReconcile(isTilingEnabled: false) == .disabled)
        scheduler.flushIfNeeded()
        #expect(recorder.flushes == 1, "disabled must not leave a request for the next tick")
    }

    @Test("manual preparation runs only when the request can actually execute")
    @MainActor
    func manualPreparationOnlyRunsWithAFlush() {
        let (scheduler, _, recorder) = Self.makeScheduler()
        var preparations = 0

        #expect(scheduler.requestReconcile(isTilingEnabled: true) { preparations += 1 } == .ran)
        #expect(preparations == 1)

        scheduler.setGate(.dragging, open: false)
        #expect(scheduler.requestReconcile(isTilingEnabled: true) { preparations += 1 } == .queued)
        #expect(preparations == 1, "a queued request must not reset state before it runs")

        #expect(scheduler.requestReconcile(isTilingEnabled: false) { preparations += 1 } == .disabled)
        #expect(preparations == 1, "a disabled request must not reset state")
        #expect(recorder.flushes == 1)
    }

    @Test("a closed gate turns a manual request into one queued dirty mark")
    @MainActor
    func manualRequestQueuesBehindGate() {
        let (scheduler, _, recorder) = Self.makeScheduler()

        scheduler.setGate(.settling, open: false)
        #expect(scheduler.requestReconcile(isTilingEnabled: true) == .queued)
        #expect(scheduler.requestReconcile(isTilingEnabled: true) == .queued)
        #expect(recorder.flushes == 0)

        scheduler.setGate(.settling, open: true)
        scheduler.flushIfNeeded()
        scheduler.flushIfNeeded()
        #expect(recorder.flushes == 1)
    }

    // MARK: - 6 执行期间到达的事件不能被吞掉

    /// 这条钉的是三步顺序：**先清标记 → 再跑 → 跑完再查标记**。
    ///
    /// 反过来（先跑、跑完再清）会让执行期间到达的事件被一起抹掉。症状是"窗口被挪走却永远拉不回"，
    /// 而它与"AX 通知根本没订阅上"完全一样，靠日志分辨不出来——所以只能在类型这一层钉住。
    @Test("an event arriving during a flush leaves the mark dirty afterwards")
    @MainActor
    func aMarkArrivingDuringAFlushSurvives() {
        let (scheduler, _, recorder) = Self.makeScheduler()

        // 跑这一趟的时候，又一条窗口事实到达了。
        var arrived = false
        recorder.duringFlush = { [weak scheduler] in
            guard !arrived else { return }
            arrived = true
            scheduler?.setNeedsLayout()
        }

        scheduler.setNeedsLayout()
        scheduler.flushIfNeeded()
        #expect(recorder.flushes == 1)

        // 那一趟跑完之后，标记仍是脏的：下一个节拍必须再跑一次。
        recorder.duringFlush = nil
        scheduler.flushIfNeeded()
        #expect(recorder.flushes == 2, "an event that arrived mid-flush must not be cleared with the mark")
    }

    // MARK: - 7 定时器真的每 0.3 秒查一次

    /// 这条证明"定时器只查标记"这一半：节拍响一次就查一次，但只有脏了才跑。
    ///
    /// 不用真 `Timer`：真定时器要求真的等 0.3 秒，而且断言"响了三次"要靠时序运气。
    @Test("the tick asks once per interval and runs the pass only while dirty")
    @MainActor
    func theTickAsksEveryInterval() {
        let (scheduler, schedule, recorder) = Self.makeScheduler()

        scheduler.start()
        #expect(schedule.intervals == [LayoutScheduler.defaultInterval], "the injected schedule must see the interval the scheduler chose")
        #expect(schedule.intervals == [0.3], "0.3s is the interval this ticket keeps: it does not change the value")

        // 不脏：三次节拍什么也不跑，但确实问了三次（`fire` 被调三次，每次只问标记）。
        schedule.tick()
        schedule.tick()
        schedule.tick()
        #expect(recorder.flushes == 0)

        // 置脏之后的第一趟节拍就跑。
        scheduler.setNeedsLayout()
        schedule.tick()
        #expect(recorder.flushes == 1, "the tick after a mark must run the pass")

        // 标记已清，后面两趟节拍不该再跑。
        schedule.tick()
        schedule.tick()
        #expect(recorder.flushes == 1)

        scheduler.stop()
        #expect(schedule.cancels == 1, "stop must cancel the registered tick")
    }

    /// `start()` 重复调用只在第一次注册：装配点可能被调用两次，两套定时器会让节拍变成 0.15 秒。
    @Test("starting twice registers one tick")
    @MainActor
    func startingTwiceRegistersOnce() {
        let (scheduler, schedule, _) = Self.makeScheduler()

        scheduler.start()
        scheduler.start()
        #expect(schedule.intervals.count == 1)

        scheduler.stop()
        scheduler.stop()
        #expect(schedule.cancels == 1, "stopping twice must not cancel a tick that is already gone")
    }
}
