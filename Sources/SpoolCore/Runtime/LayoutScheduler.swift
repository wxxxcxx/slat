import Foundation

/// 一个已经注册好的重复节拍。
///
/// 只留 `cancel` 一个动作：调度器不读定时器的状态，起停都由自己记着。
@MainActor
protocol ScheduledTick: AnyObject {
    func cancel()
}

/// 重复节拍注册的 port。
///
/// 注入它是为了让"每 0.3 秒查一次标记"这件事可以被断言，而不必真的等 0.3 秒：生产实现是真
/// `Timer`，测试用假时钟。与 `DesktopReading` / `WindowWriting` / `DiagnosticsReporting` 一样，
/// 系统能力从构造参数进来。
@MainActor
protocol TickSchedule {

    /// 按 `interval` 秒重复调用 `fire`，返回可以撤销这次注册的凭据。
    func schedule(every interval: TimeInterval, _ fire: @escaping @MainActor () -> Void) -> any ScheduledTick
}

/// `TickSchedule` 的生产实现：主运行循环上的 `Timer`。
@MainActor
final class TimerTickSchedule: TickSchedule {

    private final class Tick: ScheduledTick {

        private var timer: Timer?

        init(interval: TimeInterval, fire: @escaping @MainActor () -> Void) {
            timer = Timer.scheduledTimer(withTimeInterval: interval, repeats: true) { _ in
                Task { @MainActor in fire() }
            }
        }

        func cancel() {
            timer?.invalidate()
            timer = nil
        }
    }

    init() {}

    func schedule(every interval: TimeInterval, _ fire: @escaping @MainActor () -> Void) -> any ScheduledTick {
        Tick(interval: interval, fire: fire)
    }
}

/// 布局调度器：决定"现在该不该跑一趟对账"的唯一地方。
///
/// 事件只置脏，定时器只查标记，脏了才跑。AX 窗口事实提供快速路径；Session Window Set observer
/// 每秒发现全会话窗口存在性/on-screen 变化并同样只置脏。用户仍可通过 Manual Reconcile 显式请求一趟
/// 完整对账。跑什么由 `SyncTick` 的步骤表决定，这里只回答"什么时候跑"。
///
/// 脏标记不对外暴露：调用方只能"要求再跑一趟"，读不到"要不要跑"。闸门关闭时标记必须保留——
/// 丢掉标记的表现是某一次变化永久不被处理。
///
/// Spec: `.scratch/standin-spaces/issues/07-event-driven-reconciliation.md`；`GLOSSARY.md` 的
/// Layout Scheduler / Dirty Mark / Gate 三个词条。
/// 一次 Manual Reconcile 请求的同步结果，也是 RPC 的 wire 状态。
public enum ReconcileOutcome: String, Sendable {

    /// 两扇 Gate 全开，完整 `Reconcile / Sync Tick` 已在返回前执行。
    case ran

    /// 至少一扇 Gate 关闭；没有执行，幂等 Dirty Mark 留给下一趟定时检查。
    case queued

    /// 平铺已暂停；没有读写，也没有新增 Dirty Mark。
    case disabled
}

@MainActor
final class LayoutScheduler {

    /// "此刻不能跑对账"的两个开关。
    enum Gate: Hashable {

        /// 一次窗口写入正在等落地。结算轮询会泵运行循环，对账可能插进那次写入的中间。
        case settling

        /// 正在拖窗口换位。这一趟会把正在拖的窗口插回树里。
        case dragging
    }

    /// 定时器间隔。构造参数只为测试注入，不是用户可配置项。
    let interval: TimeInterval

    /// 默认间隔。本票不改这个值。
    static let defaultInterval: TimeInterval = 0.3

    private let schedule: any TickSchedule

    /// 一趟对账要跑的全部内容。由装配点提供，调度器不知道对账是什么。
    private let flush: @MainActor () -> Void

    /// "世界变了、需要再跑一趟对账"这一个布尔事实。重复置脏与置脏一次等价。
    private var isDirty = false

    /// 当前关闭着的闸门；空集表示门全开。
    private var closedGates: Set<Gate> = []

    private var tick: (any ScheduledTick)?

    init(
        interval: TimeInterval = LayoutScheduler.defaultInterval,
        schedule: any TickSchedule = TimerTickSchedule(),
        flush: @escaping @MainActor () -> Void
    ) {
        self.interval = interval
        self.schedule = schedule
        self.flush = flush
    }

    // MARK: - Input

    /// 置脏。幂等：重复到达与到达一次等价。
    func setNeedsLayout() {
        isDirty = true
    }

    /// 开关一扇闸门。只改状态，不主动排程：闸门打开后靠下一趟定时器看到"脏 + 开"再跑。
    func setGate(_ gate: Gate, open: Bool) {
        if open {
            closedGates.remove(gate)
        } else {
            closedGates.insert(gate)
        }
    }

    // MARK: - Manual requests

    /// 用户请求一趟 Manual Reconcile。返回状态由本调度器唯一判定。
    ///
    /// 与定时路径共用同一组闸门和 dirty mark，但“闸门全开”时强制跑一趟：Manual Reconcile 的语义
    /// 是核对系统事实，不能因为当前没有事件置脏就退化成空操作。先清标记再执行，执行期间到达的新事实
    /// 会重新置脏，留给下一趟定时检查。
    ///
    /// `prepareForManualRun` 只在暂停/闸门检查确认请求真的会立即执行后调用。调用方用它重置那些
    /// “定时路径已经停手”的尝试状态；queued 与 disabled 不能提前重置，否则一次未执行的请求会改变
    /// 后续定时对账的行为。
    func requestReconcile(
        isTilingEnabled: Bool,
        prepareForManualRun: () -> Void = {}
    ) -> ReconcileOutcome {
        guard isTilingEnabled else { return .disabled }
        guard closedGates.isEmpty else {
            isDirty = true
            return .queued
        }

        prepareForManualRun()
        executeFlush()
        return .ran
    }

    // MARK: - Timed flush

    /// 定时器每 `interval` 秒调一次：脏且门全开就跑一趟，否则什么都不做。
    ///
    /// 三步的顺序是本类型的核心，不能改：**先清标记 → 再跑 → 跑完再查标记**。反过来（先跑、跑完
    /// 再清）会把执行期间到达的事件一起抹掉，症状是"窗口被挪走却永远拉不回"，与"事件根本没订阅
    /// 上"完全一样，查起来极难。跑的过程中到达的事件把标记重新置真，那一趟留给下一个节拍——不在
    /// 这里递归，否则自我写入的回声会变成忙等。
    func flushIfNeeded() {
        // 闸门关闭时标记必须保留：不清、不丢，等下一趟再看。
        guard isDirty, closedGates.isEmpty else { return }

        executeFlush()
    }

    /// Manual 与定时两条入口共用的执行段。
    ///
    /// 先清标记再执行是两条路径共同的安全条件：执行期间到达的事实会重新置脏，留给下一趟。
    private func executeFlush() {
        isDirty = false
        flush()
    }

    // MARK: - Lifecycle

    func start() {
        guard tick == nil else { return }
        tick = schedule.schedule(every: interval) { [weak self] in
            self?.flushIfNeeded()
        }
    }

    func stop() {
        tick?.cancel()
        tick = nil
    }
}
