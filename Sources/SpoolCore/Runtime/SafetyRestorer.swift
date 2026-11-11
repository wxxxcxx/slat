import SpoolOS
import AppKit

/// The two crash-safety flows: pull windows back from the previous run's parking spots, and put them
/// back on screen before quitting.
///
/// Both are "move a real window so the user can see it again", and neither needs the tree, the layer
/// or the focus owner: only window geometry. The collaborators are the managed-window set, because a
/// proxy existing is exactly the evidence that a window was parked offscreen — that is the state
/// graceful restore has to undo — and the read/write ports, because neither flow may touch a window
/// object directly.
///
/// Spec: `.scratch/space-isolation/spec.md` §5.5.
@MainActor
final class SafetyRestorer {

    private let managed: ManagedWindows
    private let desktop: DesktopReading
    private let writer: WindowWriting

    /// 复原写入被拒时的报告口：复原失败意味着窗口仍停在用户看不见的地方，必须留证据。
    private let diagnostics: DiagnosticsReporting

    init(
        managed: ManagedWindows,
        desktop: DesktopReading = SystemDesktop(),
        writer: WindowWriting = SystemWindowWriter(),
        diagnostics: DiagnosticsReporting = NoopDiagnostics()
    ) {
        self.managed = managed
        self.desktop = desktop
        self.writer = writer
        self.diagnostics = diagnostics
    }

    /// Orphan Rescue: On startup, restores windows located offscreen from previous abnormal shutdowns.
    ///
    /// 返回值不是附带信息：调用方（RPC 载荷与命令行的成功判定）除了它没有别的办法知道召回真的
    /// 发生了。`offscreen` 只数真的尝试过写入的窗口（读到 frame 且判定为屏外的那些），屏内窗口
    /// 不算"试过"。
    ///
    /// 同时报"枚举到几个窗口"与"其中几个读得到 frame"，因为有一种真实的失败形态这两个数之外的
    /// 一切都答不出来：窗口仍在、而 AX 连 `frame` 都读不到时，既判不出它在不在屏外（读不到就判
    /// 不出它在哪），也不能当成"没有窗口要召回"。少了这一对数字，那种状态会被报成"无事可做"并
    /// 退出 0——用户实际遇到过的最坏状态（五个窗口全在屏外、一个都召不回来）正是这样被说成成功的。
    @discardableResult
    func orphanRescue() -> RescueOutcome {
        let screenBounds = ScreenGeometry.target(in: desktop.displays()).visibleFrame
        let allWindows = desktop.windows(filter: .standardVisible, on: nil)

        var readable = 0
        var offscreen = 0
        var moved = 0

        for facts in allWindows {
            guard let live = desktop.window(facts.id), let frame = live.frame else { continue }
            readable += 1

            // 我们自己停到屏外的窗口不是孤儿。State 3 / State 4 把真实窗口停在 `offscreenCorner`
            // 上，几何上与"上个进程留下的孤儿"完全一样，所以几何判不出两者的区别；能判出来的是
            // 每窗口最后写下的那条 `LayoutEffect`——`parksRealWindow` 为真就说明是我们亲手停的。
            //
            // 这不是"少救一个"：这条记录只在布局真的写过这个窗口之后才存在，而布局只写树里的窗口。
            // 所以排除的恰好是"本进程正在用它"的那批，孤儿（本进程还没纳入任何层）不在其中。
            if managed.lastAppliedEffect(for: live.id)?.parksRealWindow == true { continue }

            let isOffscreen = (frame.x >= screenBounds.maxX - 5) ||
                              (frame.y >= screenBounds.maxY - 5) ||
                              (frame.maxX <= screenBounds.minX + 5)

            if isOffscreen {
                // Restore onto center of screen
                let rescueRect = Rect(
                    x: screenBounds.midX - 300,
                    y: screenBounds.midY - 200,
                    width: 600,
                    height: 400
                )
                // 每召回一个窗口都是一次用户看得见的转移：它从屏外回到屏内。
                diagnostics.stateTransition(
                    "window rescued from offscreen",
                    fields: [DiagnosticField.window: "\(live.id.rawValue)"]
                )
                offscreen += 1
                if place(live.id, at: rescueRect, knownTitle: live.title) { moved += 1 }
            }
        }
        return RescueOutcome(
            scanned: allWindows.count,
            readable: readable,
            offscreen: offscreen,
            moved: moved
        )
    }

    /// Graceful Restore: Moves all parked offscreen windows back into visible screen bounds on shutdown.
    ///
    /// 返回值是"没能复原的窗口数"。它必须被回传：09 号票的现场就是 4 个停放窗口里 2 个留在屏外，
    /// 而 `spool quit` 打印了 ✅ —— 用户看到的成功与窗口的实际位置相反，且没有任何地方记下差额。
    ///
    /// 每个失败窗口都已经由 `place` 报过一条 `error` 级诊断（带窗口标识与原因），所以这里只负责
    /// 把数字交出去，不再重复报告。
    @discardableResult
    func gracefulRestore() -> Int {
        let screenBounds = ScreenGeometry.target(in: desktop.displays()).visibleFrame
        var unrestored = 0
        for winID in managed.proxiedWindowIDs {
            let restoreRect = Rect(
                x: screenBounds.midX - 350,
                y: screenBounds.midY - 250,
                width: 700,
                height: 500
            )
            if !place(winID, at: restoreRect) { unrestored += 1 }
        }
        return unrestored
    }

    /// 把窗口搬回 `rect`，成功与否按**读回来的实际位置**判，不按"写入没抛错"判。
    ///
    /// 返回值的判据是这一张票的核心。写入不抛错只说明系统接受了这次写入，不说明窗口到位了：
    /// 09 号票实测到的一种形态是尺寸写进去了、原点停在缩放前的位置，系统三次写入全部返回成功，
    /// 而窗口仍在离屏角。所以这里写完之后重新读一次窗口的位置，读回来落在 `rect` 上才算成功。
    ///
    /// 每次尝试之间要等一段再重试。窗口的移动带一段约 250ms 的动画，写完立刻读回来会读到目标值、
    /// 而窗口还在路上；实测（同一张票）一次性的"写完就读"会把还在动画中的窗口判成失败。所以读回
    /// 之前先让窗口走完动画。重试仍然要整次调用 `writer.place`：那个协议以钉原点收尾，只补写尺寸
    /// 会反过来把原点弹回缩放前的位置。
    ///
    /// 重试有上限：`restoreAttempts` 次、每次等 `restoreSettleMs`。上限存在的理由是失败必须收口——
    /// 一个不会回来的窗口不该让退出流程一直等下去，而"等不到"与"回来了"一样需要被报告。
    ///
    /// 标题经 `privateFields` 走，窗口标识与原因公开。标题只在失败时才读：成功路径上多一次可访问性
    /// 往返是纯浪费。`knownTitle` 让手上已有 `LiveWindow` 的调用方免掉那次读。
    ///
    /// 返回成功与否，因为"写入被系统拒绝"与"窗口已经不在"对召回来说是同一件坏事：窗口没回来。
    /// 调用方拿它计数：`orphanRescue` 报"救回几个"，`gracefulRestore` 报"几个没复原"。
    @discardableResult
    private func place(_ windowID: WindowID, at rect: Rect, knownTitle: String? = nil) -> Bool {
        var lastRefusal: (any Error)?
        for attempt in 1...Self.restoreAttempts {
            do {
                try writer.place(windowID, at: rect, clamping: true)
            } catch let refusal {
                lastRefusal = refusal
            }

            // 先立刻读一次：已经到位的窗口（大多数）不该为了一次成功付出等待。它同时也是
            // "窗口本来就在目标上"这条最常见的路径，代价只有一次可访问性读。
            if windowLanded(at: rect, windowID: windowID) { return true }

            // 没到位就等窗口走完移动动画再读。窗口的移动是带动画的，立刻读回来会读到它还在路上的
            // 位置——实测就是这样把正在回来的窗口判成失败的。
            Thread.sleep(forTimeInterval: Self.restoreSettle)
            if windowLanded(at: rect, windowID: windowID) { return true }

            // 再试之前确认窗口还在：用户关掉它之后继续重写没有意义，也不该算进"系统拒绝"。
            if attempt < Self.restoreAttempts, desktop.window(windowID) == nil {
                lastRefusal = lastRefusal ?? SpoolError.windowNotFound(windowID)
                break
            }
        }

        if let lastRefusal {
            diagnostics.writeRefused(
                windowID,
                error: lastRefusal,
                title: knownTitle ?? desktop.window(windowID)?.title
            )
        } else {
            // 写入都被接受了，窗口却不在目标上：这不是"系统拒绝"，所以不能报成拒绝——
            // 报成拒绝会把排查方向指向"应用不接受写入"，而真实原因通常相反。
            diagnostics.report(
                DiagnosticEvent(
                    level: .error,
                    message: "window did not come back on screen",
                    fields: [
                        DiagnosticField.window: "\(windowID.rawValue)",
                        DiagnosticField.reason: "target \(Self.describe(rect)), "
                            + "actual \(desktop.window(windowID)?.frame.map(Self.describe) ?? "unreadable")",
                    ],
                    privateFields: (knownTitle ?? desktop.window(windowID)?.title).map {
                        [DiagnosticField.title: $0]
                    } ?? [:]
                )
            )
        }
        return false
    }

    /// 窗口是否真的落在了 `rect` 上：原点按 `WindowWriteTolerance.origin`、尺寸按
    /// `WindowWriteTolerance.size`，与写入侧和布局侧同一套量。
    ///
    /// 读不到位置就是"没到位"：读不到不是证据，而在复原流程里它意味着用户仍然看不见那个窗口。
    private func windowLanded(at rect: Rect, windowID: WindowID) -> Bool {
        guard let frame = desktop.window(windowID)?.frame else { return false }
        return abs(frame.x - rect.x) <= WindowWriteTolerance.origin
            && abs(frame.y - rect.y) <= WindowWriteTolerance.origin
            && abs(frame.width - rect.width) <= WindowWriteTolerance.size
            && abs(frame.height - rect.height) <= WindowWriteTolerance.size
    }

    /// 复原的一次尝试等多久让窗口走完移动动画：实测约 250ms 收敛，这里留一点余量。
    static let restoreSettle: TimeInterval = 0.3

    /// 复原最多试几次。三个窗口同时复原时最坏约 3 × 0.3s，仍在退出流程可接受的量级内。
    static let restoreAttempts = 3

    private static func describe(_ rect: Rect) -> String {
        "(\(Int(rect.x)),\(Int(rect.y))) \(Int(rect.width))x\(Int(rect.height))"
    }
}

/// 一次孤儿召回的结果：枚举了几个窗口、其中几个读得到位置、几个在屏外、真的动了几个。
///
/// 存在的理由：召回失败时窗口仍停在用户看不见的地方，而命令行只能靠几个数字知道这件事。
/// 只有布尔（成功/失败）分不出"三个里回来两个"与"一个都没回来"，而这两种情况对用户下一步
/// 该做什么完全不同：前者只差一个，后者说明那些窗口已经不在了。
///
/// `scanned` 与 `readable` 这一对回答的是另一个问题：这次召回有没有看清整个战场。`offscreen`
/// 只统计读得到 frame 的窗口，所以"零个屏外窗口"有两种成因——真的没有，或者有但一个都读不到。
/// 两者对用户的含义相反：前者收工，后者说明 Accessibility 可能指着另一个 Space。
public struct RescueOutcome: Equatable, Sendable {

    /// 枚举到的标准窗口数。不需要读 frame，所以它总是完整的。
    public let scanned: Int

    /// 其中读得到 frame 的窗口数；`scanned` 减去它就是 `unreadable`。
    public let readable: Int

    /// 读到位置且判定为屏外、本应召回的窗口数。
    public let offscreen: Int

    /// 真的动了的窗口数。
    public let moved: Int

    public init(scanned: Int, readable: Int, offscreen: Int, moved: Int) {
        self.scanned = scanned
        self.readable = readable
        self.offscreen = offscreen
        self.moved = moved
    }

    /// 连它在哪都说不出来的窗口数。
    ///
    /// 不是"读不到的屏外窗口数"：读不到就判不出它在不在屏外，所以这里数的是"我们连位置都没有"
    /// 的那批窗口。它非零而 `offscreen` 为零时，唯一的诚实结论是"没看清"，不是"没事"。
    public var unreadable: Int { scanned - readable }

    /// 判定为屏外、但写入被系统拒绝的窗口数。
    public var refused: Int { offscreen - moved }
}
