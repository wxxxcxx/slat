import Foundation
import CoreGraphics

/// 整个用户会话窗口集合的一条事实变化。
///
/// `appeared` / `disappeared` 只说明 WindowServer 元数据里有没有这个窗口；
/// `onScreenChanged` 只说明它是否仍在 on-screen 集合里。三者都不说明关闭原因。
public enum SessionWindowSetChange: Equatable, Sendable {

    case appeared(WindowID)
    case disappeared(WindowID)
    case onScreenChanged(WindowID, isOnScreen: Bool)
}

/// Session Window Set 的推送 port。
///
/// 一次轮询发现的事实差作为一批交给 Core；没有变化时完全不调用回调。调用方不需要知道
/// `CGWindowList`、轮询节奏或快照保存方式。
@MainActor
public protocol SessionWindowSetObserving: AnyObject {

    /// 非空事实差到达时调用。数组在一个轮询周期内最多出现一次。
    var onChange: (([SessionWindowSetChange]) -> Void)? { get set }

    /// 开始轮询。重复调用是幂等的。
    func start()

    /// 停止轮询并取消已注册的节拍。停止后不会再回调。
    func stop()
}

/// 一次有效读取得到的窗口集合：窗口标识到 on-screen 事实的映射。
struct SessionWindowSetSnapshot: Equatable, Sendable {

    let onScreenByWindow: [WindowID: Bool]
}

/// 查询整个会话窗口元数据的能力 seam。
///
/// 读取失败抛错；合法的空集合是成功返回一个空快照。这两个结果不能共用“空数组”表示。
@MainActor
protocol SessionWindowSetReading {

    func read() throws -> SessionWindowSetSnapshot
}

/// 可注入的重复节拍，测试只观察注册间隔与取消，不等待真实 Timer。
@MainActor
protocol SessionWindowSetPolling {

    func schedule(
        every interval: TimeInterval,
        _ fire: @escaping @MainActor () -> Void
    ) -> any SessionWindowSetScheduledPoll
}

@MainActor
protocol SessionWindowSetScheduledPoll: AnyObject {

    func cancel()
}

/// `SessionWindowSetPolling` 的生产实现：主运行循环上的 `Timer`。
@MainActor
private final class TimerSessionWindowSetPolling: SessionWindowSetPolling {

    private final class Poll: SessionWindowSetScheduledPoll {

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

    func schedule(
        every interval: TimeInterval,
        _ fire: @escaping @MainActor () -> Void
    ) -> any SessionWindowSetScheduledPoll {
        Poll(interval: interval, fire: fire)
    }
}

/// 用 WindowServer 元数据覆盖整个用户会话的读取 adapter。
///
/// 使用 `.optionAll`（不是 `.optionOnScreenOnly`），因此不可见 Space 里的窗口也在集合中；桌面元素
/// 在查询层排除，Spool 自身进程和 50×50 以下的辅助面在统一过滤器里排除。整条路径只读元数据，不碰 AX。
@MainActor
private final class SystemSessionWindowSetReader: SessionWindowSetReading {

    private enum ReadError: Error, CustomStringConvertible {
        case windowServerUnavailable

        var description: String {
            switch self {
            case .windowServerUnavailable:
                return "CGWindowListCopyWindowInfo returned no window metadata"
            }
        }
    }

    func read() throws -> SessionWindowSetSnapshot {
        guard let infoList = CGWindowListCopyWindowInfo(
            [.optionAll, .excludeDesktopElements],
            kCGNullWindowID
        ) as? [[CFString: Any]] else {
            throw ReadError.windowServerUnavailable
        }

        var onScreenByWindow: [WindowID: Bool] = [:]
        for dictionary in infoList {
            guard let window = WindowEnumerator.makeWindow(from: dictionary),
                  let included = WindowEnumerator.filtered(
                    window,
                    filter: .anywhereAnyWindow
                  ) else {
                continue
            }
            onScreenByWindow[included.id] = included.isOnScreen
        }
        return SessionWindowSetSnapshot(onScreenByWindow: onScreenByWindow)
    }
}

/// Session Window Set observer 的生产实现。
///
/// 每次成功读取都与上一次**有效**快照比较；相同快照不回调。查询失败时上一份快照保持不变，
/// 因而后续成功读取会继续与它比较，不会把一次失败误当成“所有窗口都没了”。
@MainActor
public final class SystemSessionWindowSetObserver: SessionWindowSetObserving {

    /// 全 session 元数据轮询的固定间隔。不是用户配置项。
    public static let pollingInterval: TimeInterval = 1

    public var onChange: (([SessionWindowSetChange]) -> Void)?

    private let reader: any SessionWindowSetReading
    private let diagnostics: any DiagnosticsReporting
    private let polling: any SessionWindowSetPolling
    private var scheduledPoll: (any SessionWindowSetScheduledPoll)?
    private var lastValidSnapshot: SessionWindowSetSnapshot?
    private var reportedConsecutiveFailure = false

    public convenience init() {
        self.init(
            reader: SystemSessionWindowSetReader(),
            diagnostics: UnifiedLogDiagnostics(category: "desktop"),
            polling: TimerSessionWindowSetPolling()
        )
    }

    init(
        reader: any SessionWindowSetReading,
        diagnostics: any DiagnosticsReporting,
        polling: any SessionWindowSetPolling
    ) {
        self.reader = reader
        self.diagnostics = diagnostics
        self.polling = polling
    }

    public func start() {
        guard scheduledPoll == nil else { return }
        scheduledPoll = polling.schedule(every: Self.pollingInterval) { [weak self] in
            self?.poll()
        }
    }

    public func stop() {
        scheduledPoll?.cancel()
        scheduledPoll = nil
    }

    private func poll() {
        guard scheduledPoll != nil else { return }

        let snapshot: SessionWindowSetSnapshot
        do {
            snapshot = try reader.read()
            reportedConsecutiveFailure = false
        } catch {
            guard !reportedConsecutiveFailure else { return }
            reportedConsecutiveFailure = true
            diagnostics.report(
                DiagnosticEvent(
                    level: .error,
                    message: "session window snapshot query failed",
                    fields: [DiagnosticField.reason: String(describing: error)]
                )
            )
            return
        }

        let changes = Self.changes(from: lastValidSnapshot, to: snapshot)
        lastValidSnapshot = snapshot
        guard !changes.isEmpty else { return }
        onChange?(changes)
    }

    private static func changes(
        from old: SessionWindowSetSnapshot?,
        to new: SessionWindowSetSnapshot
    ) -> [SessionWindowSetChange] {
        guard let old else {
            return new.onScreenByWindow.keys
                .sorted { $0.rawValue < $1.rawValue }
                .map(SessionWindowSetChange.appeared)
        }

        let disappeared = Set(old.onScreenByWindow.keys)
            .subtracting(new.onScreenByWindow.keys)
            .sorted { $0.rawValue < $1.rawValue }
            .map(SessionWindowSetChange.disappeared)
        let appeared = Set(new.onScreenByWindow.keys)
            .subtracting(old.onScreenByWindow.keys)
            .sorted { $0.rawValue < $1.rawValue }
            .map(SessionWindowSetChange.appeared)
        let onScreenChanged = new.onScreenByWindow.keys
            .sorted { $0.rawValue < $1.rawValue }
            .compactMap { windowID -> SessionWindowSetChange? in
                guard old.onScreenByWindow[windowID] != new.onScreenByWindow[windowID],
                      let isOnScreen = new.onScreenByWindow[windowID] else {
                    return nil
                }
                return .onScreenChanged(windowID, isOnScreen: isOnScreen)
            }

        return disappeared + appeared + onScreenChanged
    }
}
