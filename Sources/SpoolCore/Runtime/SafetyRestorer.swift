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
    func gracefulRestore() {
        let screenBounds = ScreenGeometry.target(in: desktop.displays()).visibleFrame
        for winID in managed.proxiedWindowIDs {
            let restoreRect = Rect(
                x: screenBounds.midX - 350,
                y: screenBounds.midY - 250,
                width: 700,
                height: 500
            )
            place(winID, at: restoreRect)
        }
    }

    /// 复原写入，失败不再静默：窗口仍停在屏外时，这是唯一能查到"为什么没回来"的地方。
    ///
    /// 标题经 `privateFields` 走，窗口标识与原因公开。标题只在失败时才读：成功路径上多一次可访问性
    /// 往返是纯浪费。`knownTitle` 让手上已有 `LiveWindow` 的调用方免掉那次读。
    ///
    /// 返回成功与否，因为"写入被系统拒绝"与"窗口已经不在"对召回来说是同一件坏事：窗口没回来。
    /// 调用方拿它计数，`gracefulRestore` 拿它忽略（那条流程没有汇报对象）。
    @discardableResult
    private func place(_ windowID: WindowID, at rect: Rect, knownTitle: String? = nil) -> Bool {
        do {
            try writer.place(windowID, at: rect, clamping: true)
            return true
        } catch let refusal {
            diagnostics.writeRefused(
                windowID,
                error: refusal,
                title: knownTitle ?? desktop.window(windowID)?.title
            )
            return false
        }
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
