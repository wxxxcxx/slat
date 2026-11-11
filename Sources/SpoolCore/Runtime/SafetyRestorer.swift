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
    /// 发生了。`attempted` 只数真的尝试过写入的窗口（屏外的那些），屏内窗口不算"试过"。
    @discardableResult
    func orphanRescue() -> RescueOutcome {
        let screenBounds = ScreenGeometry.target(in: desktop.displays()).visibleFrame
        let allWindows = desktop.windows(filter: .standardVisible, on: nil)

        var attempted = 0
        var moved = 0

        for facts in allWindows {
            guard let live = desktop.window(facts.id), let frame = live.frame else { continue }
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
                attempted += 1
                if place(live.id, at: rescueRect, knownTitle: live.title) { moved += 1 }
            }
        }
        return RescueOutcome(attempted: attempted, moved: moved, refused: attempted - moved)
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

/// 一次孤儿召回的结果：试了几个窗口、真的动了几个、被拒了几次。
///
/// 存在的理由：召回失败时窗口仍停在用户看不见的地方，而命令行只能靠一个数字知道这件事。
/// 只有布尔（成功/失败）分不出"三个里回来两个"与"一个都没回来"，而这两种情况对用户下一步
/// 该做什么完全不同：前者只差一个，后者说明那些窗口已经不在了。
public struct RescueOutcome: Equatable, Sendable {
    public let attempted: Int
    public let moved: Int
    public let refused: Int
}
