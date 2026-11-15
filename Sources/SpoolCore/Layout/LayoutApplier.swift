import SpoolOS
import AppKit
import SpoolSettings

/// What one layout pass writes for one window, reduced to exactly the values those writes read.
///
/// The pass has three kinds of side effect — place the real window, show a proxy over it and park it
/// offscreen, and register or unregister the background snapshot — and each one reads a small, fixed
/// set of values. This type is that set. Two states that produce equal `LayoutEffect`s produce the
/// same writes, so a pass that finds the recorded effect still equal has nothing left to do.
///
/// Reducing to the effect rather than comparing whole `WindowTileState`s matters in one case: State 2
/// carries the `containerRect` it is centred in, but the pass never writes that rect — it writes the
/// real window's frame, which already encodes the centring. A container that moved under a centred
/// window it still centres at the same place is not a reason to touch the window again.
///
/// Spec: `.scratch/layout-core/spec.md` §3.
enum LayoutEffect: Equatable, Sendable {

    /// State 1 / 2: the real window is placed on screen, any proxy is dropped and the snapshot target
    /// is unregistered.
    case placeRealWindow(frame: Rect)

    /// State 3: the proxy is shown at `proxyRect`, the real window is parked at `offscreenRect`, and
    /// the background worker is registered to feed the proxy at `targetAspectRatio` / `bestCaptureSize`.
    case snapshotProxy(
        proxyRect: Rect,
        offscreenRect: Rect,
        targetAspectRatio: Double,
        bestCaptureSize: Size
    )

    /// State 4: the proxy is shown at `proxyRect`, the real window is parked at `offscreenRect`, and
    /// the snapshot target is unregistered.
    case iconProxy(proxyRect: Rect, offscreenRect: Rect)

    init(_ state: WindowTileState) {
        switch state {
        case .normal(let frame):
            self = .placeRealWindow(frame: frame)
        case .centered(let frame, _):
            // The container rect deliberately drops out: State 2's only write is the centred frame.
            self = .placeRealWindow(frame: frame)
        case .blurSnapshotProxy(let proxyRect, let offscreenRect, let ratio, let captureSize):
            self = .snapshotProxy(
                proxyRect: proxyRect,
                offscreenRect: offscreenRect,
                targetAspectRatio: ratio,
                bestCaptureSize: captureSize
            )
        case .iconOnlyProxy(let proxyRect, let offscreenRect):
            self = .iconProxy(proxyRect: proxyRect, offscreenRect: offscreenRect)
        }
    }

    /// Where the effect puts the real window: the parking rect when it is parked, the visible frame
    /// otherwise.
    var realWindowFrame: Rect {
        switch self {
        case .placeRealWindow(let frame):
            return frame
        case .snapshotProxy(_, let offscreenRect, _, _), .iconProxy(_, let offscreenRect):
            return offscreenRect
        }
    }

    /// Whether the effect parks the real window offscreen and stands a proxy in for it.
    var parksRealWindow: Bool {
        switch self {
        case .placeRealWindow:
            return false
        case .snapshotProxy, .iconProxy:
            return true
        }
    }
}

/// The four-state evaluation turned into real geometry on screen.
///
/// This is a pass, not an owner: it holds no state of its own, and the two things it writes — the
/// tree's geometry and the managed windows' proxies and snapshot registrations — belong to whoever
/// passed them in. So it is a free function over those two rather than a type that has to own or
/// re-derive either.
///
/// It returns the layout of the pass so the caller can draw the overlays that depend on it. The
/// applier does not know the backdrop or the split handles exist.
///
/// A pass only repeats a window's side effects when that window actually needs them. The pass runs far
/// more often than the geometry changes — on every reconciliation tick, on every split drag, and twice
/// on every Space switch — and its writes are visible: an `orderFront` on a proxy and an `AXPosition`
/// write on a parked window both make WindowServer repaint. `needsApply` decides whether a window can
/// be left alone, and it never trusts the recorded effect alone: it also asks Accessibility where the
/// real window is now.
///
/// Floating windows are deliberately absent: they are not in `ContainerTree`, so `allLeaves()` never
/// yields one, and their geometry stays whatever the user and the application put it at. This is why
/// the layer is kept beside the tree rather than inside it — a layout pass cannot flatten a float by
/// accident.
///
/// Spec: `.scratch/layout-core/spec.md` §3, `.scratch/floating-layer/spec.md` §7.5.
@MainActor
enum LayoutApplier {

    /// 位置容差，单位点：判断"真实窗口的原点还在上一趟摆的地方"时用它。它就是写入侧读回原点时用的
    /// 那一个常量（`WindowWriteTolerance.origin`），尺寸比较则用 `sizeTolerance`。
    ///
    /// Accessibility 报回来的原点是 WindowServer 已经取整过的，而 `computeLayout` 产出的是带小数的
    /// 容器矩形，精确比较永远不会成立、跳过也就永远不会发生。1 点能吸收取整，又小到足以让用户或应用
    /// 真的挪动过的窗口仍算"挪动过"。
    ///
    /// 与尺寸那一条同一个理由：只靠注释互相指认的两个字面量迟早会分头漂移，而差值落在两者之间时
    /// 两侧会给出相反的结论——写入侧认为到位、不再重试，这里认为没到位、每 0.3s 重写一次。
    static let frameTolerance: Double = WindowWriteTolerance.origin

    /// 尺寸容差，单位点，与 `SystemWindowWriter.place` 自己的写后判定阈值**是同一个常量**。
    ///
    /// 两个量原本各写一份 1.0 / 2.0，于是差值落在 (1.0, 2.0] 时双方会给出相反的结论：writer 认为这次
    /// 写入已经到位、不再重试，这里却认为没到位、每 0.3s 重写一次注定被夹住的尺寸。系统把窗口夹到
    /// 某个离散宽度不是"窗口被挪走了"，那是它对一次合法写入的答复；把它当漂移就会得到永不收敛的布局。
    ///
    /// 现在两边都读 `WindowWriteTolerance.size`：只靠注释互相指认的两个字面量迟早会分头漂移。
    ///
    /// 位置同理读 `WindowWriteTolerance.origin`（见 `frameTolerance`）：拖动与圆角取整都在 1 点这个
    /// 量级，放宽它会牺牲"窗口被拖偏就拉回"这条既有行为，所以两个方向都要用同一个数字。
    static let sizeTolerance: Double = WindowWriteTolerance.size

    /// Applies container geometry to all managed tiled windows and returns the layout of the pass.
    ///
    /// 读写都经注入的 port：`desktop` 回答"窗口现在在哪、限制多少"，`writer` 表达"把它摆到哪"。
    /// 屏幕几何由调用方传入，布局应用不再自己去枚举显示器。
    @discardableResult
    static func apply(
        tree: ContainerTree,
        managed: ManagedWindows,
        config: LayoutConfig,
        geometry: ScreenGeometry,
        desktop: DesktopReading,
        writer: WindowWriting,
        diagnostics: DiagnosticsReporting,
        interactive: Bool = false
    ) -> [UUID: Rect] {
        let started = CFAbsoluteTimeGetCurrent()
        let metricsMark = SpoolPerformanceMetrics.shared.counterMark()
        var layoutWrites = 0
        var layoutSkips = 0
        defer {
            SpoolPerformanceMetrics.shared.recordLayoutPass(
                milliseconds: (CFAbsoluteTimeGetCurrent() - started) * 1_000,
                targets: tree.allLeaves().count,
                writes: layoutWrites,
                skips: layoutSkips,
                startedAt: metricsMark
            )
        }
        let screenBounds = geometry.visibleFrame
        let layouts = tree.computeLayout(in: screenBounds)
        let leaves = tree.allLeaves()
        let liveWindows = desktop.liveWindows(leaves.map(\.1))

        for (leafNode, winID) in leaves {
            guard let containerRect = layouts[leafNode.id] else { continue }
            guard let live = liveWindows[winID] else { continue }

            // Read the four endpoint states for this pass. Unknown is not a constraint value:
            // the current frame is a conservative provisional minimum, and ManagedWindows keeps
            // a bounded retry mark so a later successful read can replace that provisional bound.
            let limits = interactive
                ? (managed.cachedLimits(for: winID) ?? desktop.limits(of: winID))
                : desktop.limits(of: winID)
            managed.observeConstraintSnapshot(limits, for: winID)
            let state = TilingEvaluator.evaluate(
                limits: limits.effectiveForLayout(currentFrame: live.frame ?? live.cgBounds),
                containerRect: containerRect,
                screenBounds: screenBounds,
                config: config
            )

            let effect = LayoutEffect(state)
            let lastApplied = managed.lastAppliedEffect(for: winID)

            // The live frame is only worth reading when the recorded effect already matches: on every
            // other path this window is applied regardless, and the read would be a wasted round trip.
            let liveFrame = lastApplied == effect ? liveFrame(of: live, against: effect) : nil

            // 系统不照办时不能每趟都重写。`needsApply` 在没有记录或记录变了时无条件为真，这是对的；
            // 但同一条记录连续几趟都没在实时几何上得到确认时，它同样为真——按它走就是 0.3s 一趟、
            // 永远重写同一个注定失败的尺寸。AX 连位置都读不到时更糟：每趟多一条 `error`。
            //
            // 连续 `ManagedWindows.unconfirmedRetryLimit` 趟没确认之后停手，并报一条 `error`：这条记录
            // 说的是我们自己写过什么，而系统给的是另一个答案——它永久夹住了一次写入（真机实测：容器
            // 455 宽、应用永不小于 480），所以不变量没破，破的是"记录与实时不符必然意味着引擎记错了"
            // 这个前提，见 ADR-0006「修订三」。两种情形措辞分开：读不到是系统不让我们看它在哪，读到了
            // 不符是系统不照办这次写入。两者都会在没有这一次停手时永不收敛，所以共用同一个计数器。
            if lastApplied == effect, !liveWindowIsInPlace(effect, liveFrame: liveFrame) {
                if managed.unconfirmedStreak(for: winID) >= ManagedWindows.unconfirmedRetryLimit {
                    // 已经放弃过这个窗口：这一趟既不写，也不再报。
                    continue
                }
                if managed.recordUnconfirmedPass(winID) {
                    diagnostics.report(
                        DiagnosticEvent(
                            level: .error,
                            message: unconfirmedMessage(liveFrame: liveFrame),
                            fields: [DiagnosticField.window: "\(winID.rawValue)"]
                        )
                    )
                    continue
                }
            } else {
                managed.clearUnconfirmedPass(winID)
            }

            guard needsApply(effect: effect, lastApplied: lastApplied, liveFrame: liveFrame) else {
                layoutSkips += 1
                reportSkip(winID, state: state, diagnostics: diagnostics)
                continue
            }

            layoutWrites += 1
            // Crossing the proxy boundary is an appearance transition, not a continuous real-window resize.
            // Restoring from offscreen must keep the enhanced-UI animation guard even during an interactive pass.
            let interactiveWrite = interactive && lastApplied?.parksRealWindow != true
            apply(
                state,
                to: live,
                managed: managed,
                writer: writer,
                diagnostics: diagnostics,
                interactive: interactiveWrite
            )
            managed.recordAppliedEffect(effect, for: winID)
        }

        return layouts
    }

    /// 停手那一报的措辞，按"读不到"与"读到了却不符"分开。
    ///
    /// 两种情形的下一步是同一件事（停手），但排查方向相反：读不到要问 Accessibility 为什么答不出窗口
    /// 在哪，读到了不符要问这个应用为什么把写下去的几何改成另一个值。合成一句会在日志里丢掉这条区分；
    /// 原先那句 `unconfirmed` 对第二种尤其误导——"还没确认"听起来像我们没等到，事实是系统明确回了
    /// 一个不同的答案。
    private static func unconfirmedMessage(liveFrame: Rect?) -> String {
        liveFrame == nil
            ? "window frame unreadable on consecutive passes"
            : "window frame not as requested on consecutive passes"
    }

    /// Reports "this pass left this window alone", with the four-state decision behind it.
    ///
    /// 逐窗口决策属于 `debug`，而布局每秒每窗口都跑，所以这个调用点必须自己先问 `isEnabled`：级别关掉
    /// 时连字段字典都不构造。这也正是把级别判断留在报告处、只把短路留给调用点的原因——短路是性能问题，
    /// 级别是语义问题。
    ///
    /// 一条事件同时带跳过原因与四态选择：排查"窗口为什么没动"时，两者缺一都答不上。
    private static func reportSkip(
        _ windowID: WindowID,
        state: WindowTileState,
        diagnostics: DiagnosticsReporting
    ) {
        guard diagnostics.isEnabled(.debug) else { return }
        diagnostics.report(
            DiagnosticEvent(
                level: .debug,
                message: "window left alone",
                fields: [
                    DiagnosticField.window: "\(windowID.rawValue)",
                    DiagnosticField.reason: "already in place",
                    DiagnosticField.state: stateLabel(state),
                ]
            )
        )
    }

    /// 四态的短标签：日志里要能一眼筛出"这一趟走的是哪一档"，而不是读一整段矩形描述。
    private static func stateLabel(_ state: WindowTileState) -> String {
        switch state {
        case .normal:
            return "normal"
        case .centered:
            return "centered"
        case .blurSnapshotProxy:
            return "blur snapshot proxy"
        case .iconOnlyProxy:
            return "icon only proxy"
        }
    }

    /// Reads the part of the real window's frame that `effect` has to verify.
    ///
    /// A parking effect compares the origin only (`liveWindowIsInPlace`), so it reads the position and
    /// skips the size: a parked window's size belongs to the snapshot worker, which resizes it to the
    /// capture size on its own schedule. Every other effect compares the whole frame and pays for it.
    private static func liveFrame(of live: LiveWindow, against effect: LayoutEffect) -> Rect? {
        guard effect.parksRealWindow else { return live.frame }
        guard let frame = live.frame else { return nil }
        return Rect(origin: frame.origin, size: effect.realWindowFrame.size)
    }

    /// Whether this pass has to repeat `effect`'s side effects for a window.
    ///
    /// Three questions, and the pass skips only when all three answer "still correct":
    ///
    /// 1. Did what the pass writes change? `LayoutEffect` equality, see that type.
    /// 2. Could the real window's frame be read? An unreadable frame is not evidence that the window
    ///    is in place, so it re-applies.
    /// 3. Is the real window still where the effect says it should be? See `liveWindowIsInPlace`.
    ///
    /// Question 3 is what makes the skip safe against a window that moved on its own: the record is a
    /// claim about the past, and only Accessibility can answer about the present.
    static func needsApply(
        effect: LayoutEffect,
        lastApplied: LayoutEffect?,
        liveFrame: Rect?
    ) -> Bool {
        guard lastApplied == effect else { return true }
        return !liveWindowIsInPlace(effect, liveFrame: liveFrame)
    }

    /// Whether a real window is still where `effect` expects it: position within `frameTolerance`,
    /// size within `sizeTolerance`.
    ///
    /// A parking effect compares the origin only. The pass parks the window at `offscreenRect` and the
    /// snapshot worker then keeps resizing that same parked window to `bestCaptureSize`, so the size of
    /// a parked window is the worker's business: a size that disagrees is not evidence of a moved
    /// window and must not cost an `AXPosition` write on every pass.
    ///
    /// A placed effect compares the whole frame. The user can see that window, so a size the
    /// application changed underneath it has to be undone.
    static func liveWindowIsInPlace(_ effect: LayoutEffect, liveFrame: Rect?) -> Bool {
        guard let liveFrame else { return false }

        let expected = effect.realWindowFrame
        guard sameOrigin(liveFrame, expected) else { return false }
        guard effect.parksRealWindow else {
            return abs(liveFrame.width - expected.width) <= sizeTolerance
                && abs(liveFrame.height - expected.height) <= sizeTolerance
        }
        return true
    }

    private static func sameOrigin(_ lhs: Rect, _ rhs: Rect) -> Bool {
        abs(lhs.x - rhs.x) <= frameTolerance && abs(lhs.y - rhs.y) <= frameTolerance
    }

    /// Drives one window into the state the evaluator chose.
    ///
    /// The proxy states always cover first and move second: the proxy has to be visible over the
    /// container before the real window leaves it, otherwise the user sees the window jump and the
    /// container flash empty.
    private static func apply(
        _ state: WindowTileState,
        to window: LiveWindow,
        managed: ManagedWindows,
        writer: WindowWriting,
        diagnostics: DiagnosticsReporting,
        interactive: Bool
    ) {
        switch state {
        case .normal(let frame), .centered(let frame, _):
            managed.discardProxy(window.id)
            managed.unregisterSnapshot(window.id)

            // Position real window on screen
            write(window, writer: writer, diagnostics: diagnostics) {
                if interactive {
                    try writer.placeDuringInteractiveResize(window.id, at: frame, clamping: false)
                } else {
                    try writer.place(window.id, at: frame, clamping: false)
                }
            }

        case .blurSnapshotProxy(let proxyRect, let offscreenRect, let ratio, let captureSize):
            // 1. 先盖后移 (Cover First, Then Move): 先在原容器位置显示并置顶代理窗口，遮挡真实窗口
            managed.presentStandIn(for: window.id, at: proxyRect, showing: .snapshot(nil))

            // 2. 在代理窗口遮挡下，将真实窗口移至离屏位置 (保留 1px 锚点)
            write(window, writer: writer, diagnostics: diagnostics) {
                try writer.park(window.id, at: offscreenRect)
            }

            // 3. 注册后台截图轮询更新
            managed.registerSnapshot(
                windowID: window.id,
                targetAspectRatio: ratio,
                bestCaptureSize: captureSize
            )

        case .iconOnlyProxy(let proxyRect, let offscreenRect):
            // 1. 先盖后移: 先在原容器位置显示图标代理窗口
            managed.presentStandIn(for: window.id, at: proxyRect, showing: .iconOnly)

            // 2. 将真实窗口移至离屏位置
            write(window, writer: writer, diagnostics: diagnostics) {
                try writer.park(window.id, at: offscreenRect)
            }

            // 3. 从截图队列解绑
            managed.unregisterSnapshot(window.id)
        }
    }

    /// Runs one real-window write, reporting a refusal instead of swallowing it.
    ///
    /// 布局是"尽力而为"的：系统拒绝一次写入时，这一趟仍然必须推进，否则一个不可移动的窗口会让整个
    /// Space 停在旧几何上。所以错误在这里收口，级别由 `writeRefused` 定成 `error`：引擎没有破自己的
    /// 不变量，是对端拒绝了写入，用户看得见而引擎无能为力。
    ///
    /// 标题经 `privateFields` 走：它是用户内容，不该以明文进统一日志，而窗口标识与原因是排查问题的
    /// 公开坐标。
    ///
    /// Spec: `.scratch/architecture-reset/spec.md` §diagnostics.
    private static func write(
        _ window: LiveWindow,
        writer: WindowWriting,
        diagnostics: DiagnosticsReporting,
        _ body: () throws -> Void
    ) {
        do {
            try body()
        } catch let refusal {
            diagnostics.writeRefused(window.id, error: refusal, title: window.title)
        }
    }
}
