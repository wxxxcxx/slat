import SpoolOS
import AppKit

/// The two floating geometry commands, and the busy flag that keeps them exclusive with everything
/// else.
///
/// A command is three stages, per §9.4: ask whether the window accepts the write; write; then read
/// back over a settle window to learn what actually happened. The return code alone cannot answer
/// that — macOS reports success for a write it ignores — so the outcome is judged from the readings.
///
/// The settle poll pumps the run loop rather than sleeping, because this runs on the main actor: a
/// `Thread.sleep` here would freeze the menu bar and stall the 0.3s sync tick for the whole settle
/// window. The cost is that the sync timer and re-entrant RPC requests really do run mid-command,
/// which is why the busy flag exists — it is raised for exactly the duration of that pump.
///
/// 窗口本身不再是被调用的对象：能不能移动/缩放、现在在哪，问读数 port；写到哪里，交写入器。
/// 写入以任务为单位，所以"先改尺寸、再把原点挪回去"这一对写操作在 `place` 里合成一次。
///
/// Spec: `.scratch/floating-layer/spec.md` §4.
@MainActor
final class FloatingGeometryCommands {

    private let desktop: DesktopReading
    private let writer: WindowWriting

    /// 浮动几何写入被拒时的报告口：用户按了方向键却没看到窗口动，证据只在这里。
    private let diagnostics: DiagnosticsReporting

    /// 结算闸门开合的通知，由装配点转告 `LayoutScheduler.setGate`。
    ///
    /// 反向依赖不成立：调度器不该知道浮动几何，这里也不该知道对账。于是只在状态真的变了时喊一声，
    /// 谁关心谁去接。
    var onSettlingChange: ((Bool) -> Void)?

    init(
        desktop: DesktopReading = SystemDesktop(),
        writer: WindowWriting = SystemWindowWriter(),
        diagnostics: DiagnosticsReporting = NoopDiagnostics()
    ) {
        self.desktop = desktop
        self.writer = writer
        self.diagnostics = diagnostics
    }

    /// Set while a command is polling for its read-back.
    ///
    /// The poll pumps the run loop, which means the 0.3s sync timer can fire mid-command. The sync
    /// pass must not run then: it could classify, insert or remove windows before the command has
    /// read its verdict. A focus check that arrives meanwhile is recorded instead of run.
    private(set) var isSettling = false {
        didSet {
            guard isSettling != oldValue else { return }
            onSettlingChange?(isSettling)
        }
    }

    /// A focus check that arrived while `isSettling` was up.
    private(set) var pendingFocusCheck = false

    /// Whether that deferred check came from a mouse click, which takes a different path.
    private(set) var pendingFocusCheckFromClick = false

    /// Records that a focus check must run once the settle window closes.
    func deferFocusCheck(fromClick: Bool) {
        pendingFocusCheck = true
        if fromClick {
            pendingFocusCheckFromClick = true
        }
    }

    /// Clears the deferred request without running it.
    ///
    /// Used by a focus check that runs normally while no settle is in flight: whatever was deferred
    /// has now been answered, so a later settle must not run it a second time.
    func acknowledgeDeferredFocusCheck() {
        pendingFocusCheck = false
        pendingFocusCheckFromClick = false
    }

    /// Hands back the deferred request, if any, and clears it.
    func takeDeferredFocusCheck() -> Bool? {
        guard pendingFocusCheck else { return nil }
        let fromClick = pendingFocusCheckFromClick
        acknowledgeDeferredFocusCheck()
        return fromClick
    }

    /// Forces the flag. Used by the tests and by the RPC busy gate, both of which observe the busy
    /// state without a real geometry write.
    func overrideSettling(_ value: Bool) {
        isSettling = value
    }

    // MARK: - Commands

    /// Moves `windowID` by one step. Silent when it cannot move.
    @discardableResult
    func move(_ direction: Direction, windowID: WindowID?) -> GeometryOutcome? {
        guard let windowID, let window = desktop.window(windowID) else { return nil }
        // Probing the position attribute, not the size one: a window can accept one and refuse the
        // other, and asking the wrong question would block a move that works.
        guard window.isMovable else { return .refused }
        guard let before = window.frame else { return nil }

        let target = FloatingGeometry.moveTarget(from: before, direction: direction)
        place(windowID, at: target, title: window.title)

        guard let observed = settledFrame(of: windowID, differingFrom: before) else {
            return GeometryOutcome.refused
        }
        return FloatingGeometry.outcome(before: before, requested: target, observed: observed)
    }

    /// Resizes `windowID` by one step. Silent when it cannot resize.
    @discardableResult
    func resize(_ direction: Direction, windowID: WindowID?) -> GeometryOutcome? {
        guard let windowID, let window = desktop.window(windowID) else { return nil }
        guard window.isResizable else { return .refused }
        guard let before = window.frame else { return nil }

        let target = FloatingGeometry.resizeTarget(from: before, direction: direction)
        let newSize = Size(width: max(1, target.size.width), height: max(1, target.size.height))
        let requested = Rect(origin: target.origin, size: newSize)
        // Resizing to the left / up moves the origin as well as changing the size: the opposite edge has
        // to stay put, and a size write alone leaves the window anchored at its old origin. `place`
        // carries both writes in one task, in the order that keeps the origin stable.
        place(windowID, at: requested, title: window.title)

        guard let observed = settledFrame(of: windowID, differingFrom: before) else {
            return GeometryOutcome.refused
        }
        return FloatingGeometry.outcome(before: before, requested: requested, observed: observed)
    }

    /// 一次浮动几何写入。失败仍然继续读回（写入可能落地了但读数超时），但拒绝本身要留证据。
    private func place(_ windowID: WindowID, at rect: Rect, title: String?) {
        do {
            try writer.place(windowID, at: rect, clamping: false)
        } catch let refusal {
            diagnostics.writeRefused(windowID, error: refusal, title: title)
        }
    }

    /// Polls the window's geometry until it differs from `before`, or gives up.
    ///
    /// The write lands 50–55ms later on this machine, so a single immediate read reports the old
    /// geometry and would make every write look refused. Returns `nil` when nothing changed within
    /// the settle window, which the caller turns into `.refused`.
    private func settledFrame(of windowID: WindowID, differingFrom before: Rect) -> Rect? {
        let deadline = Date().addingTimeInterval(FloatingGeometry.settleTimeout)
        var observed: Rect?

        isSettling = true
        defer { isSettling = false }

        while Date() < deadline {
            RunLoop.current.run(
                mode: .default,
                before: Date().addingTimeInterval(FloatingGeometry.settlePollInterval)
            )
            guard let current = desktop.window(windowID)?.frame else { continue }
            if !FloatingGeometry.rectsEqual(current, before) {
                observed = current
                break
            }
        }
        return observed
    }
}
