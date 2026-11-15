import Foundation
import SpoolOS

/// The windows the runtime manages, and what stands in for each one while it is parked offscreen.
///
/// This type owns the state that answers "what is managed, and where does it live": the floating
/// layer, the three classification caches, the record of what each stand-in currently looks like, and
/// the background snapshot worker that feeds those stand-ins. On the pre-split coordinator those were
/// six separate fields written from five different sections, so any change to membership policy meant
/// editing a class with seven other reasons to change.
///
/// The stand-in record stays beside the membership because a stand-in exists exactly while a managed
/// window is parked: whoever removes the window must take down its stand-in in the same breath.
/// Splitting them would put that pairing back in the coordinator. The windows themselves live behind
/// `StandInPresenter`, so this type never touches an `NSWindow`.
///
/// Nothing here probes Accessibility: `WindowClassifier`'s stage-two probe arrives as the
/// `querySizeSettable` argument, so this type is testable without a real window. The caches exist
/// because that probe costs one cross-process round trip while the sync tick runs every 0.3s.
///
/// Spec: `.scratch/floating-layer/spec.md` §1, §9.2, §9.5, §9.7.3, §9.7.6.
@MainActor
final class ManagedWindows {

    /// Something the user did to a proxy window.
    enum ProxyEvent {
        /// The user clicked the proxy: focus the real window.
        case clicked(WindowID)
        /// The proxy moved under a drag.
        case dragged(WindowID, cursor: Point)
        /// The drag ended.
        case dropRequested(WindowID, cursor: Point)
    }

    /// Where a window ended up after a layer toggle.
    enum LayerMove: Equatable {
        /// It left the layer and joined the tree at `nodeID`.
        case becameTiled(nodeID: UUID?)
        /// It left the tree and joined the layer.
        case becameFloating(WindowID)
    }

    /// The floating layer for the active Space.
    ///
    /// Kept beside the Container Tree rather than inside it: floating windows have no parent, no children
    /// and no ratios, so they cannot join `ContainerNode` without breaking `computeLayout`'s promise
    /// to lay out every node.
    let floatingLayer = FloatingLayer()

    /// Where proxy interaction is reported.
    ///
    /// One closure rather than three, because a proxy can be clicked or dragged and both are the same
    /// "the user touched a stand-in" fact.
    var onProxyEvent: ((ProxyEvent) -> Void)?

    /// Called at the end of `forget`, so the runtime can repair focus.
    ///
    /// This type cannot do it — it does not know who holds focus — but the pre-split `forget` always
    /// re-checked the focus fallback right after removing the window, so the removal is reported and
    /// the owner of focus answers it.
    var onForget: ((WindowID) -> Void)?

    /// Cached classification for every window the runtime manages.
    private(set) var classCache: [WindowID: WindowClass] = [:]

    /// Cached answer to "does this window accept a size write", the stage-two probe.
    private(set) var sizeSettableCache: [WindowID: Bool] = [:]

    /// Last observed AX subrole per window, used to detect a runtime subrole change.
    private(set) var subroleCache: [WindowID: String?] = [:]

    /// New-window constraints can arrive after the first AX/WindowServer read. Keep a bounded retry
    /// budget so the layout gets another pass after a later read succeeds.
    private static let constraintRetryLimit = 5
    private var constraintRetryCounts: [WindowID: Int] = [:]
    private var constraintReadsThisPass: Set<WindowID> = []
    private var constraintSnapshots: [WindowID: WindowLimits] = [:]
    private(set) var needsConstraintRetry = false

    /// The last `LayoutEffect` a layout pass actually carried out, per window.
    ///
    /// The record is what lets a pass leave a window alone: an effect that is unchanged and whose real
    /// window still sits where it was put needs no proxy update, no `orderFront`, no frame write and no
    /// snapshot registration. It lives here rather than in `LayoutApplier` because the applier holds
    /// nothing between passes — its writes are this type's proxies and this type's membership — and
    /// because anything that removes a window has to drop its record in the same breath, which is the
    /// rule `ManagedWindows` already follows for the proxy table.
    ///
    /// The record is a claim about the past, not a constraint: `LayoutApplier.needsApply` re-reads the
    /// real window's frame before it trusts it.
    private var lastAppliedEffects: [WindowID: LayoutEffect] = [:]

    /// 每个窗口连续多少趟"记录的那条布局仍没在实时几何上得到确认"。
    ///
    /// 用来在系统持续不照办时停手。`needsApply` 在没有记录、或记录变了时无条件返回真；记下来的还是
    /// 同一条效果、而实时几何持续与之不符时，它同样返回真——若只按这个判定走，0.3s 一趟的 tick 会
    /// 永远重写同一个注定失败的尺寸，AX 连位置都读不到时更会每趟多一条 `error`。连续
    /// `unconfirmedRetryLimit` 趟之后停手并报一条 `error`：系统永久夹住了一次写入，它给的是否定答复，
    /// 不是我们的不变量破了，见 ADR-0006「修订三」。
    ///
    /// 计数封顶在上限，于是"已达上限"这一事实只需要这一个字典表达，不需要第二个"已放弃"集合。
    private var unconfirmedStreaks: [WindowID: Int] = [:]

    /// 连续多少趟未确认就认定这条布局不会落地。2 就是 spec 写的"连续两次"。
    ///
    /// 取 2 而不是更大：一次没确认可能是 AX 的一个瞬时读不到，连续两次则是系统在拒绝这次写入。
    static let unconfirmedRetryLimit = 2

    /// 替身呈现 port。替身窗口的建、摆、毁全在它自己那边，这里只知道"给谁立替身"。
    ///
    /// Spec: `.scratch/architecture-reset/spec.md` §能力层的接口形态.
    let standIns: StandInPresenter

    /// Background capture loop feeding the proxies.
    private let snapshotWorker: OffscreenSnapshotWorker

    /// 状态转移的报告口：替身首次出现是用户看得见的一步，且只有这里知道"首次"。
    private let diagnostics: DiagnosticsReporting

    init(
        snapshotRefreshIntervalMilliseconds: Int,
        desktop: DesktopReading = SystemDesktop(),
        writer: WindowWriting = SystemWindowWriter(),
        standIns: StandInPresenter? = nil,
        capture: Capture = SystemCapture(),
        diagnostics: DiagnosticsReporting = NoopDiagnostics()
    ) {
        let presenter = standIns ?? SystemStandInPresenter(desktop: desktop)
        self.standIns = presenter
        self.diagnostics = diagnostics
        self.snapshotWorker = OffscreenSnapshotWorker(
            refreshIntervalMs: snapshotRefreshIntervalMilliseconds,
            desktop: desktop,
            writer: writer,
            capture: capture,
            diagnostics: diagnostics
        )

        // 替身的三种手势回到这里，再由 `onProxyEvent` 交出去。接线放在构造时，与截图回调同一处，
        // 于是"用户碰了替身"只有一条上报路径。
        if let system = presenter as? SystemStandInPresenter {
            system.onClicked = { [weak self] windowID in
                self?.onProxyEvent?(.clicked(windowID))
            }
            system.onDragChanged = { [weak self] windowID, cursor in
                self?.onProxyEvent?(.dragged(windowID, cursor: cursor))
            }
            system.onDragEnded = { [weak self] windowID, cursor in
                self?.onProxyEvent?(.dropRequested(windowID, cursor: cursor))
            }
        }
        // Bound at construction, exactly where the pre-split coordinator bound it: the worker is only
        // *started* later, but a proxy created before that must already be reachable by the snapshot
        // callback.
        snapshotWorker.onSnapshotReady = { [weak self] windowID, screenshot in
            Task { @MainActor [weak self] in
                guard let self else { return }
                // 帧是异步后到的：矩形取自上一趟布局记下的那条，内容换成刚拍到的帧。替身已经不在
                // 场上时不再呈现——它被 `dismiss` 掉之后，这条回调不该让一个已消失的替身复活。
                guard let rect = self.presentedRects[windowID] else { return }
                self.standIns.present(standIn: windowID, at: rect, showing: .snapshot(screenshot))
            }
        }
        // 缺权限时把替身降级成纯图标：截图这条路径已经走不通，再显示一个空截图框只会让人以为还在拍。
        // 目标仍注册在 worker 里，权限恢复后下一拍成功就会把截图重新呈现上去，所以这里不需要额外状态。
        snapshotWorker.onPermissionDenied = { [weak self] windowID in
            Task { @MainActor [weak self] in
                guard let self else { return }
                guard let rect = self.presentedRects[windowID] else { return }
                self.standIns.present(standIn: windowID, at: rect, showing: .iconOnly)
            }
        }
    }

    /// 每个替身最近一次呈现的矩形，供异步截图回调原地更新内容。
    ///
    /// 与 `lastAppliedEffects` 分开放：那条记录的是"这一趟写入产生了什么"，这条记录的是"替身现在
    /// 长在哪个矩形上"，截图回调要的是后者。
    private var presentedRects: [WindowID: Rect] = [:]

    // MARK: - Constraint reads

    func beginLayoutPass() {
        needsConstraintRetry = false
        constraintReadsThisPass.removeAll(keepingCapacity: true)
    }

    /// Records one per-window constraint snapshot for the current layout pass. Missing fields trigger
    /// a bounded dirty mark; complete snapshots clear that window's retry budget.
    func observeConstraintSnapshot(_ limits: WindowLimits, for windowID: WindowID) {
        constraintSnapshots[windowID] = limits
        guard constraintReadsThisPass.insert(windowID).inserted else { return }
        guard limits.hasUnknownBounds else {
            constraintRetryCounts.removeValue(forKey: windowID)
            return
        }

        let attempts = constraintRetryCounts[windowID, default: 0] + 1
        constraintRetryCounts[windowID] = attempts
        if attempts <= Self.constraintRetryLimit {
            needsConstraintRetry = true
        }
    }

    /// Returns the last constraint snapshot without crossing into the app again. Live drags use this cache so
    /// they pay AX constraint reads once per ordinary layout pass, not once per mouse event.
    func cachedLimits(for windowID: WindowID) -> WindowLimits? {
        constraintSnapshots[windowID]
    }

    // MARK: - Classification

    /// Classifies a window into tiled / floating / ignored, reusing cached answers.
    ///
    /// Stage one is free, so it runs every time. Stage two costs one Accessibility round trip per
    /// window and therefore runs once: its answer is cached and only dropped when the window is
    /// forgotten or its subrole changes. This is the rule that keeps a 0.3s sync tick from turning
    /// into one AX probe per window per tick.
    ///
    /// Spec: `.scratch/floating-layer/spec.md` §2, §9.7.6.
    func classify(
        id: WindowID,
        facts: WindowFacts,
        querySizeSettable: () -> Bool
    ) -> WindowClass {
        // Detect runtime subrole change: invalidate the cache only when both old and new are non-nil
        // and differ (or when going from an initial nil to a concrete non-nil subrole). A transient
        // nil reading (AX hiccup) on an already-classified window is NOT a subrole change.
        if let newSubrole = facts.subrole {
            if let previousSubrole = subroleCache[id] {
                if let prev = previousSubrole {
                    if prev != newSubrole {
                        invalidate(id)
                        subroleCache[id] = newSubrole
                    }
                } else {
                    // Transitioned from initial nil to concrete subrole
                    invalidate(id)
                    subroleCache[id] = newSubrole
                }
            } else {
                subroleCache[id] = newSubrole
            }
        } else {
            // facts.subrole is nil: record .some(nil) only if the window was not recorded before
            if !subroleCache.keys.contains(id) {
                subroleCache.updateValue(nil, forKey: id)
            }
        }

        // A locally settled answer needs no probe and no cache read.
        if let settled = WindowClassifier.localClassify(facts) {
            classCache[id] = settled
            return settled
        }

        // Stage two is required. Reuse the previous answer when we have one.
        if let cached = classCache[id], cached != .ignored {
            return cached
        }

        let sizeIsSettable = sizeSettableCache[id] ?? querySizeSettable()
        sizeSettableCache[id] = sizeIsSettable

        let resolved = WindowClassifier.resolve(facts, sizeIsSettable: sizeIsSettable)
        classCache[id] = resolved
        return resolved
    }

    private func isOwnWindow(_ window: LiveWindow) -> Bool {
        window.pid.rawValue == ProcessInfo.processInfo.processIdentifier
    }

    func classify(_ window: LiveWindow) -> WindowClass {
        // Exclude Spool's own windows (overflow proxies, focus backdrop, split handles, etc.)
        if isOwnWindow(window) {
            return .ignored
        }
        return classify(id: window.id, facts: WindowFacts(window), querySizeSettable: { window.isResizable })
    }

    /// Whether the window is managed at all (tiled or floating).
    func isManaged(_ window: LiveWindow) -> Bool {
        if isOwnWindow(window) {
            return false
        }
        guard classify(window) != .ignored else { return false }
        if window.isMinimized || window.isFullScreen { return false }
        // 应用隐藏状态由读数侧填（`LiveWindow.isHidden`）：核心模块不自己去问 `NSRunningApplication`，
        // 见 ADR-0008。
        if window.isHidden { return false }
        return true
    }

    // MARK: - Membership

    /// 这个窗口是不是我们的：曾经被分类为 `tiled` 或 `floating`。
    ///
    /// 判据读的是 `classCache`——那份缓存只装"引擎真的纳管过的窗口"，`invalidate` 与
    /// `pruneCaches` 会在窗口离开或消失时清掉。它回答的是一个**过去时**的问题（"我们管过它吗"），
    /// 与 `isManaged(_:)` 回答的现在时（"它现在还算不算受管"）刻意分开：
    ///
    /// 复原流程要找的正是"我们管过、而它现在在屏外"的那批，而 `isManaged(_:)` 的分类器在
    /// `WindowFacts.isOnScreen` 为假时直接答 `.ignored`——用它当判据会先把候选全部排除。所以
    /// "受不受管"这件事只能从这份缓存里读，不能重新分类一次。
    ///
    /// 一次字典查表，没有系统调用：调用方可以在枚举每一个窗口时都问一遍。
    func isOurWindow(_ windowID: WindowID) -> Bool {
        switch classCache[windowID] {
        case .tiled, .floating: return true
        case .ignored, nil: return false
        }
    }

    /// Records that a window became tiled.
    ///
    /// The subrole entry is written only when the live window could be read, and is written with a nil
    /// value when the read succeeded but the subrole is nil. The next classification therefore
    /// re-probes in exactly the cases it did before the split.
    func recordTiled(_ windowID: WindowID, liveWindow: LiveWindow?) {
        classCache[windowID] = .tiled
        if let liveWindow {
            subroleCache[windowID] = liveWindow.subrole
        }
    }

    /// Records that a window became floating, including the size-settability answer the caller already
    /// had to read in order to move the window.
    func recordFloating(_ windowID: WindowID, sizeIsSettable: Bool, liveWindow: LiveWindow?) {
        floatingLayer.cache(windowID, as: .floating, sizeIsSettable: sizeIsSettable)
        classCache[windowID] = .floating
        sizeSettableCache[windowID] = sizeIsSettable
        if let liveWindow {
            subroleCache[windowID] = liveWindow.subrole
        }
    }

    /// Drops every cached classification and the layer membership for a window that is gone.
    func forget(_ windowID: WindowID) {
        classCache.removeValue(forKey: windowID)
        sizeSettableCache.removeValue(forKey: windowID)
        subroleCache.removeValue(forKey: windowID)
        lastAppliedEffects.removeValue(forKey: windowID)
        unconfirmedStreaks.removeValue(forKey: windowID)
        constraintSnapshots.removeValue(forKey: windowID)
        floatingLayer.remove(windowID)
        onForget?(windowID)
    }

    /// Drops cache entries for windows that no longer exist anywhere in the OS.
    func pruneCaches(toLive liveIDs: Set<WindowID>) {
        classCache = classCache.filter { liveIDs.contains($0.key) }
        sizeSettableCache = sizeSettableCache.filter { liveIDs.contains($0.key) }
        subroleCache = subroleCache.filter { liveIDs.contains($0.key) }
        lastAppliedEffects = lastAppliedEffects.filter { liveIDs.contains($0.key) }
        unconfirmedStreaks = unconfirmedStreaks.filter { liveIDs.contains($0.key) }
        constraintSnapshots = constraintSnapshots.filter { liveIDs.contains($0.key) }
    }

    /// Drops floats that are no longer manageable.
    ///
    /// Pruned against "still manageable", not merely "still open": a float that the user minimised, made
    /// fullscreen, or whose application hid stays open forever, so pruning on "open" alone would leave
    /// it in the navigation order and the raise sequence with no way to reach it.
    ///
    /// Spec: `.scratch/floating-layer/spec.md` §7.6.
    func pruneFloats(toManageable manageable: Set<WindowID>) {
        floatingLayer.prune(toLive: manageable)
    }

    private func invalidate(_ windowID: WindowID) {
        classCache.removeValue(forKey: windowID)
        sizeSettableCache.removeValue(forKey: windowID)
        floatingLayer.invalidate(windowID)
    }

    // MARK: - Applied layout state

    /// What the last layout pass carried out for this window, or `nil` if no pass has applied it yet.
    ///
    /// `nil` is the answer for every window the first time a pass sees it, which is exactly what the
    /// first visit to a Space needs: with no record, nothing is skipped and the whole Space is laid out.
    func lastAppliedEffect(for windowID: WindowID) -> LayoutEffect? {
        lastAppliedEffects[windowID]
    }

    /// Records that a layout pass has just carried out `effect` for this window.
    ///
    /// 这里不动未确认连击。写记录这一侧不知道"确认过没有"，清零会把这个计数抹成永远到不了上限：
    /// 置放路径（State 1 / 2）每一趟都先丢掉记录、再写下同一条记录。清零只有一处——`LayoutApplier`
    /// 那一趟确认了窗口在位上时。
    func recordAppliedEffect(_ effect: LayoutEffect, for windowID: WindowID) {
        lastAppliedEffects[windowID] = effect
    }

    /// Drops the record, so the next pass applies this window unconditionally.
    func forgetAppliedEffect(_ windowID: WindowID) {
        lastAppliedEffects.removeValue(forKey: windowID)
        unconfirmedStreaks.removeValue(forKey: windowID)
    }

    // MARK: - Unconfirmed layout

    /// 记一趟"上一趟记下的布局没能确认落到实时几何上"，返回是否刚刚跨到上限。
    ///
    /// 只有跨到上限的那一趟返回真：调用点据此报一条 `error`，之后每一趟都用 `unconfirmedStreak` 读到
    /// 上限、既不再写也不再报。计数封顶在上限，于是"是否已放弃"不需要第二个字典来表达。
    func recordUnconfirmedPass(_ windowID: WindowID) -> Bool {
        let previous = unconfirmedStreaks[windowID] ?? 0
        guard previous < Self.unconfirmedRetryLimit else { return false }
        let next = previous + 1
        unconfirmedStreaks[windowID] = next
        return next == Self.unconfirmedRetryLimit
    }

    /// 这一趟确认了窗口在位上，或换了一条新效果：连击清零。
    func clearUnconfirmedPass(_ windowID: WindowID) {
        unconfirmedStreaks.removeValue(forKey: windowID)
    }

    /// 用户显式请求 Manual Reconcile：允许每个已停手的窗口再试一次。
    ///
    /// 只清重试计数，不清 `lastAppliedEffects`。下一趟仍会用实时 frame 验证同一条 effect；
    /// 如果窗口已经回到位，它会正常跳过，否则会真正重写一次。这样手动恢复不会退化成“全量重绘”。
    func retryAllUnconfirmedLayouts() {
        unconfirmedStreaks.removeAll(keepingCapacity: true)
    }

    /// 当前连击数，`unconfirmedRetryLimit` 为上限。
    func unconfirmedStreak(for windowID: WindowID) -> Int {
        unconfirmedStreaks[windowID] ?? 0
    }

    // MARK: - Proxy windows

    /// Starts the background snapshot loop.
    func startProxyCapture() {
        snapshotWorker.start()
    }

    func stopProxyCapture() {
        snapshotWorker.stop()
    }

    /// 呈现 `windowID` 的替身，并记下它现在长在哪个矩形上。
    ///
    /// 引擎表达"立替身"的唯一入口：窗口的建与接线都在 port 后面，这里只管把引擎坐标系里的矩形与
    /// 该显示的那一态交给它。
    func presentStandIn(for windowID: WindowID, at rect: Rect, showing content: StandInContent) {
        // 替身首次出现是用户看得见的转移；已经有替身的窗口只是换内容或挪位置，不该每趟都报一遍。
        // 判断放在这里而不是替身 port 里，因为 port 不知道"之前有没有"。
        let isFirstAppearance = presentedRects[windowID] == nil
        presentedRects[windowID] = rect
        standIns.present(standIn: windowID, at: rect, showing: content)
        if isFirstAppearance {
            diagnostics.stateTransition(
                "stand-in appeared",
                fields: [DiagnosticField.window: "\(windowID.rawValue)"]
            )
        }
    }

    /// Orders a proxy out of the display and drops it.
    ///
    /// Safe for a window with no proxy: the migration and removal paths clean up unconditionally, and a
    /// tiled window never has one.
    ///
    /// The window's layout record goes with the proxy, for the same reason the proxy table is written in
    /// the same breath as membership: a record that survives a proxy it describes is a record that lies.
    /// A `LayoutEffect` carries no visibility — it says which proxy rect and parking rect were written —
    /// so it cannot notice that the proxy it describes has just been ordered out.
    ///
    /// 未确认连击不跟着记录一起清。置放路径（State 1 / 2）每一趟都顺手关掉一个本来就不存在的替身，
    /// 于是每一趟也都走到这里；在这个位置清零会让"系统连续不照办"的计数在最常见的形态下永远到不了
    /// 上限，停手也就永远不会发生。留下它也不会留谎：下一趟读不到记录时，`LayoutApplier` 走的是确认
    /// 分支之外的那一侧，那里本来就清零。
    func discardProxy(_ windowID: WindowID) {
        standIns.dismiss(for: windowID)
        presentedRects.removeValue(forKey: windowID)
        lastAppliedEffects.removeValue(forKey: windowID)
    }

    /// Orders every proxy out of the display but keeps it, which is what the paused path does:
    /// re-enabling must reuse the same proxies rather than build new ones.
    ///
    /// The layout records go, though the proxies stay. A hidden proxy is not "the last pass's state still
    /// on screen", so leaving the records would let the pass that follows re-enabling skip windows whose
    /// proxies it has just ordered out — and nothing else would notice, because a `LayoutEffect` has no
    /// visibility in it.
    func hideAllProxies() {
        // 逐条销毁而不是"藏起来"。port 只有呈现与销毁两个方法，而暂停之后再布局本来就该重新呈现
        // 一次（替身的内容——图标与截图——都要按当时的容器重新算出来）。把"藏起来"留成真实实现
        // 的私有行为会让真假两条路径走不同的分支，而这条分支正是这个 seam 要统一掉的东西。
        for windowID in presentedRects.keys {
            standIns.dismiss(for: windowID)
        }
        presentedRects.removeAll()
        lastAppliedEffects.removeAll()
        unconfirmedStreaks.removeAll()
    }

    /// Orders out and forgets every proxy, used by `stop()`.
    func discardAllProxies() {
        for windowID in presentedRects.keys {
            standIns.dismiss(for: windowID)
        }
        presentedRects.removeAll()
        lastAppliedEffects.removeAll()
        unconfirmedStreaks.removeAll()
    }

    /// The windows that currently have a proxy: exactly the ones parked offscreen.
    var proxiedWindowIDs: [WindowID] {
        Array(presentedRects.keys)
    }

    // MARK: - Snapshot registration

    func registerSnapshot(windowID: WindowID, targetAspectRatio: Double, bestCaptureSize: Size) {
        snapshotWorker.registerOrUpdate(
            windowID: windowID,
            targetAspectRatio: targetAspectRatio,
            bestCaptureSize: bestCaptureSize
        )
    }

    /// 推一拍截图轮询。
    ///
    /// 生产路径只由 worker 自己的定时器驱动；测试用它在不睡真实定时器的情况下推一拍，于是"拍到帧"
    /// 与"缺权限"两条分支都能被断言，而不必靠等待节流间隔。
    func performSnapshotRefreshPass() {
        snapshotWorker.performRefreshPass()
    }

    func unregisterSnapshot(_ windowID: WindowID) {
        snapshotWorker.unregister(windowID: windowID)
    }
}

/// 替身窗口把鼠标手势送回引擎的端口。
///
/// 生产实现是 `ManagedWindows`；测试注入自己的实现，从构造边界驱动同一台协调器，而不是把协调器的
/// 事件处理函数放宽为 internal。
@MainActor
protocol ProxyEventSource: AnyObject {
    var onProxyEvent: ((ManagedWindows.ProxyEvent) -> Void)? { get set }
}

extension ManagedWindows: ProxyEventSource {}
