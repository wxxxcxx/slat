import Foundation
import SpoolOS

/// The two crash-safety flows: pull windows back from the previous run's parking spots, and put them
/// back on screen before quitting.
///
/// Both are "move a real window so the user can see it again", and neither needs the tree, the layer
/// or the focus owner: only window geometry. The collaborators are the managed-window set and the
/// read/write ports, because neither flow may touch a window object directly.
///
/// 两个流程的名单不同，这一点是故意的，不要合并：能救谁由"谁把它停在那里的"决定。
///
/// - 救援看的是"我们的记录里没有它"：`orphanRescue` 跳过本进程亲手停的窗口（`parksRealWindow`），
///   因为那些是本进程正在用的，救回来会把布局刚摆好的 State 3 / 4 打乱。
/// - 复原看的是"用户在退出时还能不能看见它"：`gracefulRestore` **必须**包含本进程停的那些——
///   它们正是复原的主要对象。名单因此按几何取，不按替身取：替身存在只是"我们停过它"的充分
///   证据，不是必要条件，而没有替身的屏外窗口（10 号票的 Zed）正是旧名单漏掉的那一类。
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
        let screens = screenAreas()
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

            if Self.isOffscreen(frame, in: screens.visible) {
                // Restore onto center of screen
                let rescueRect = Self.centered(Self.rescueSize, in: screens.target)
                // 每召回一个窗口都是一次用户看得见的转移：它从屏外回到屏内。
                diagnostics.stateTransition(
                    "window rescued from offscreen",
                    fields: [DiagnosticField.window: "\(live.id.rawValue)"]
                )
                offscreen += 1
                if place(live.id, at: rescueRect, screens: screens.visible, knownTitle: live.title) {
                    moved += 1
                }
            }
        }
        return RescueOutcome(
            scanned: allWindows.count,
            readable: readable,
            offscreen: offscreen,
            moved: moved
        )
    }

    /// Graceful Restore: Moves all offscreen managed windows back into visible screen bounds on shutdown.
    ///
    /// 返回值是"没能复原的窗口数"。它必须被回传：09 号票的现场就是 4 个停放窗口里 2 个留在屏外，
    /// 而 `spool quit` 打印了 ✅ —— 用户看到的成功与窗口的实际位置相反，且没有任何地方记下差额。
    ///
    /// 名单按**几何**取，与 `orphanRescue()` 同一套判定，但不排除自己停的窗口（见类型注释与
    /// `restoreCandidates(on:)`）：屏外的窗口要救，屏内的窗口不碰。
    ///
    /// 每个失败窗口都已经由 `place` 报过一条 `error` 级诊断（带窗口标识与原因），所以这里只负责
    /// 把数字交出去，不再重复报告。
    @discardableResult
    func gracefulRestore() -> Int {
        let screens = screenAreas()
        let restoreRect = Self.centered(Self.restoreSize, in: screens.target)
        var unrestored = 0
        for winID in restoreCandidates(on: screens.visible) {
            if !place(winID, at: restoreRect, screens: screens.visible) { unrestored += 1 }
        }
        return unrestored
    }

    /// 判据与落点的唯一一次显示器读数。
    ///
    /// 两件事必须分开，读数却只需要一次：
    ///
    /// - `visible` 回答"在不在用户看得见的地方"，因此是**每一块**屏的可见区域。只取目标那块屏时，
    ///   副屏上的每个窗口都被判成屏外，退出时会被搬到主屏中央——名单从"有替身的"放宽到"屏外的"
    ///   之后这就是真缺陷，不再是理论边界。
    /// - `target` 回答"没救回来的窗口该摆到哪"，仍然是目标屏中央那一块。落点只有一处是刻意的：
    ///   把一个窗口从副屏搬到主屏中央，与把一个从任何位置冒出来的孤儿摆到主屏中央，是同一个动作。
    ///
    /// 没有任何显示器读数时退回 `ScreenGeometry.fallbackDisplay`（与布局的保底同一块），保持旧行为。
    private func screenAreas() -> (visible: [Rect], target: Rect) {
        let displays = desktop.displays()
        guard !displays.isEmpty else {
            let fallback = ScreenGeometry.fallbackDisplay.visibleFrame
            return (visible: [fallback], target: fallback)
        }
        return (
            visible: displays.map(\.visibleFrame),
            target: ScreenGeometry.target(in: displays).visibleFrame
        )
    }

    /// 复原的名单：现在就不在屏内、且归我们管的窗口。
    ///
    /// 两条来源，任何一条单独都会漏：
    ///
    /// 1. **我们停过的那些**（`proxiedWindowIDs` = `presentedRects.keys`）。它们在布局的账上，
    ///    不重新枚举也能拿到；`place` 会先写一次再看结果，所以读不到 frame 的窗口也包含在内——
    ///    读不到位置不能当作"它在屏内"，而它恰恰是被我们停过的那批。
    /// 2. **枚举到、归我们管、位置真的在屏外的窗口**。10 号票的 Zed 就是这一类：它没有任何替身，
    ///    于是旧的名单（只有第 1 条）完全不认识它，既不进 `unrestored` 计数也不报错，退出时的失败
    ///    是静默的。
    ///
    /// 第 2 条的枚举必须同时满足三件事，缺一件都会让 `spool quit` 出问题：
    ///
    /// - **不能要求 `kCGWindowIsOnscreen`**：真机上就有窗口停在正常位置却报 `onscreen=false`
    ///   （Zed `#14183`，`1880x495 at (20,51)`）。用会滤掉它们的那套枚举去救它们，等于把这一票要修的
    ///   东西重新漏掉一次。
    /// - **不能要求子角色**：判子角色要为全机每个窗口做一次 `AXWindows` 往返，真机实测能把退出流程
    ///   卡在 `AXUIElementCopyAttributeValue` 里几十秒（`sample` 抓到过）。退出流程不许有一次全机
    ///   AX 扫描，所以这里用 `.anywhereAnyWindow` 拿 `CGWindowList` 自己的事实，再按成员身份、
    ///   `layer` 与几何免费筛，只给留下来的少数候选读一次活状态。
    /// - **必须是我们的窗口**（`managed.isOurWindow(_:)`，`classCache` 的成员身份）。这一条是范围
    ///   的边界：不加它，任何应用停在屏外的窗口（哪怕 Spool 从没管过它）都会在退出时被拽到主屏
    ///   中央——那不是复原，是替用户改了他没要求的东西。10 号票的范围原文是"所有屏幕外的**受管**
    ///   窗口"。
    ///
    /// 成员身份这条判据不能换成 `managed.isManaged(_:)`：那个方法的分类器在 `WindowFacts.isOnScreen`
    /// 为假时直接答 `.ignored`，而"在屏外"正是我们要找的条件，于是它会先把候选全部排除。成员身份
    /// 回答的是"我们管过它吗"，一个过去时的问题，不经过分类器。
    ///
    /// 第 1 条**刻意不过这条判据**。"自己停的必须救"是 10 号的硬约束：`presentedRects` 里还在的
    /// 窗口，哪怕它的分类缓存刚被清（子角色变化触发的 `invalidate` 就会清），也仍然是本进程亲手停到
    /// 屏外的那一个，退出时必须回到用户眼前。
    ///
    /// 判据顺序按开销排：成员身份是字典查表，`layer` 与 `cgBounds` 来自 WindowServer，几何是纯算术，
    /// 三者都免费；只有全部通过之后才 `desktop.window()` 读一次活状态。
    private func restoreCandidates(on screens: [Rect]) -> [WindowID] {
        var ordered: [WindowID] = []
        var seen: Set<WindowID> = []

        for winID in managed.proxiedWindowIDs where seen.insert(winID).inserted {
            ordered.append(winID)
        }

        for facts in desktop.windows(filter: .anywhereAnyWindow, on: nil) {
            guard !seen.contains(facts.id),
                  managed.isOurWindow(facts.id),
                  facts.layer == .normal,
                  let cgFrame = facts.cgBounds,
                  Self.isOffscreen(cgFrame, in: screens),
                  let live = desktop.window(facts.id),
                  Self.isWorthRestoring(live)
            else { continue }
            seen.insert(facts.id)
            ordered.append(facts.id)
        }

        return ordered
    }

    /// 这个窗口值不值得救：最小化、全屏、隐藏应用、以及**系统不让我们移动**的窗口都不救。
    ///
    /// 前三种不是"用户看不见它、而它本该在屏内"：最小化与全屏是用户自己选的显示方式，隐藏应用则
    /// 连窗口都不在屏幕上，写几何只会让它在下次显示时出现在一个奇怪的位置。
    /// `managed.isManaged(_:)` 里同样的三条检查不能复用（见 `restoreCandidates(on:)`）。
    ///
    /// 第四条是 10 号票第一次真机验证加上的，不是推测：系统里常驻着一批**永远停在屏外的辅助面**
    /// （`AutoFill`、`Open and Save Panel Service`、`CursorUIViewService`），它们没有可访问性窗口，
    /// 位置也就不可写。把它们算进名单，`spool quit` 必然报一条
    /// `window write refused | reason=Window with WindowID(10538) was not found.` 加一条
    /// `graceful restore incomplete`——用户既看不见那个窗口，也无法让它"回来"，这条报告除了污染
    /// 日志没有别的用处。判据用"位置可写"（`isMovable` 就是 `AXPosition` 是否 settable）而不是
    /// "读得到 frame"：读得到而写不进去的窗口同样救不回来。
    ///
    /// 代价是**我们停过的**窗口里若有位置不可写的，也会被这条挡掉——但那批走的是名单第 1 条，
    /// 不经过这里，所以"自己停的必须救"这条不变量没有被削弱。
    private static func isWorthRestoring(_ live: LiveWindow) -> Bool {
        if live.isMinimized || live.isFullScreen { return false }
        if !live.isMovable { return false }
        // 应用被 Cmd+H 隐藏时它的窗口都不在屏幕上，写几何只会让它们下次显示的位置变得奇怪。
        // 这个事实由读数侧填（`LiveWindow.isHidden`），核心模块不自己去问 AppKit：ADR-0008。
        if live.isHidden { return false }
        return true
    }

    /// 屏外判定：**对每一块屏都算屏外**（`allSatisfy`）才叫屏外。
    ///
    /// 集合这一层是唯一被扩大的东西。单个矩形上的判据原样保留在 `isOutside(_:of:)` 里，理由有两条：
    ///
    /// - 判据本身在 05 / 10 两张票里被真机校准过（右、下、左三面，5 点余量，不判上方越界），
    ///   换一套判据会把"我们自己的停放矩形"与"用户拖到副屏"这两种形状混到一起，而它们必须分开。
    /// - 多屏的错误从来不在单屏判据里，而在"只拿一块屏当唯一答案"。把所有屏都试一遍之后，只有
    ///   在所有屏上都越界的窗口才真的在屏外；单屏时集合只有一个元素，`allSatisfy` 退化成原来那次
    ///   调用，行为一字不变。
    static func isOffscreen(_ frame: Rect, in screens: [Rect]) -> Bool {
        screens.allSatisfy { isOutside(frame, of: $0) }
    }

    /// 单块屏上的屏外判据：只在右、下、左三面判定，因为停在右/下边缘之外是我们自己的停放矩形，
    /// 而左边之外是拖拽越界的常见终点。上面越界（`y < 0`）不在这里判：macOS 会把窗口原点夹在
    /// 菜单栏之下，真机上没有这条形态，为它放宽判据只会把正常窗口算成屏外。
    private static func isOutside(_ frame: Rect, of screen: Rect) -> Bool {
        (frame.x >= screen.maxX - 5) ||
        (frame.y >= screen.maxY - 5) ||
        (frame.maxX <= screen.minX + 5)
    }

    /// 把窗口搬回 `rect`，成功与否按**读回来的实际位置**判，不按"写入没抛错"判。
    ///
    /// 返回值的判据是这一张票的核心。写入不抛错只说明系统接受了这次写入，不说明窗口到位了：
    /// 09 号票实测到的一种形态是尺寸写进去了、原点停在缩放前的位置，系统三次写入全部返回成功，
    /// 而窗口仍在离屏角。所以这里写完之后重新读一次窗口的位置，读回来**整帧落在任意一块屏的
    /// `visibleFrame` 内**才算成功（判据的细节见 `windowLanded`）。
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
    private func place(
        _ windowID: WindowID,
        at rect: Rect,
        screens: [Rect],
        knownTitle: String? = nil
    ) -> Bool {
        var lastRefusal: (any Error)?
        for attempt in 1...Self.restoreAttempts {
            do {
                try writer.place(windowID, at: rect, clamping: true)
            } catch let refusal {
                lastRefusal = refusal
            }

            // 先立刻读一次：已经到位的窗口（大多数）不该为了一次成功付出等待。它同时也是
            // "窗口本来就在目标上"这条最常见的路径，代价只有一次可访问性读。
            if windowLanded(in: screens, windowID: windowID) { return true }

            // 没到位就等窗口走完移动动画再读。窗口的移动是带动画的，立刻读回来会读到它还在路上的
            // 位置——实测就是这样把正在回来的窗口判成失败的。
            Thread.sleep(forTimeInterval: Self.restoreSettle)
            if windowLanded(in: screens, windowID: windowID) { return true }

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

    /// 窗口是不是已经回到了用户眼前：**整帧落在任意一块屏的 `visibleFrame` 内**就算。
    ///
    /// "任意一块"是这里唯一被扩大的判据，与 `isOffscreen(_:in:)` 的方向相反、互补：那边要求所有屏
    /// 都判成屏外才算屏外，这边要求有一块屏装得下整帧就算到位。只认目标那一块时，一个被复原/被用户
    /// 摆到副屏上的窗口会被读成"没回来"——那是假阴性，而这条诊断的代价是以后没人信它。
    ///
    /// 判据按"用户看得见"定，不按"整帧等于目标矩形"定。旧写法要求整帧等于目标 `rect`，于是把两种
    /// 不同的失败混成一个：窗口没回来（用户看不见）与窗口回来了但尺寸不合目标（用户看得见）。
    ///
    /// 这不是放宽标准，而是把标准放回它该在的地方：复原只负责"把窗口搬回可见区域"，尺寸合不合
    /// 容器是布局的事。真机上 Telegram（`minHeight=550`）与 DeepSeek（`minHeight=600`）的原点正确
    /// 到位、高度被应用夹到 584 / 600，用户明明看得见，旧判据却报"没回来"——假阴性的代价是这条
    /// 诊断以后没人信。
    ///
    /// 读不到位置就是"没到位"：读不到不是证据，而在复原流程里它意味着用户仍然看不见那个窗口。
    private func windowLanded(in screens: [Rect], windowID: WindowID) -> Bool {
        guard let frame = desktop.window(windowID)?.frame else { return false }
        return screens.contains { screen in
            frame.minX >= screen.minX
                && frame.minY >= screen.minY
                && frame.maxX <= screen.maxX
                && frame.maxY <= screen.maxY
        }
    }

    /// 复原的落点尺寸：屏幕中央一块 700×500 的窗口。
    ///
    /// 它只是**落点**，不是判据——应用允许多大就落多大，够不够得着目标与"复原成功没有"无关
    /// （见 `windowLanded`）。
    static let restoreSize = Size(width: 700, height: 500)

    /// 孤儿召回的落点尺寸：比复原小一圈，与 09 号之前手写的 600×400 保持不变。
    static let rescueSize = Size(width: 600, height: 400)

    /// 把 `size` 摆在 `bounds` 正中。两个流程共用一条算式：两个"回到屏幕中央"若各写一份数字，
    /// 迟早会有一处被改而另一处没跟着改。
    static func centered(_ size: Size, in bounds: Rect) -> Rect {
        Rect(
            x: bounds.midX - size.width / 2,
            y: bounds.midY - size.height / 2,
            width: size.width,
            height: size.height
        )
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
