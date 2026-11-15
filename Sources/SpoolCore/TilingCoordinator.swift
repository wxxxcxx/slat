import SpoolOS
import AppKit
import SpoolSettings

/// Main runtime coordinator for the Spool window manager application.
///
/// Implements .scratch/layout-core/spec.md architecture: container tree geometry, Four-State window rendering, UI
/// overlays, and crash safety.
///
/// This type is the assembly point and the public surface, not the implementation. Each
/// responsibility it used to carry inline now has its own type, wired together in one `init`:
/// `WindowModel` (Spaces, trees, membership, reconciliation, layer toggle), `ManagedWindows`
/// (classification caches, proxies, snapshots), `FocusController` (focus owner, commands, backdrop, OS
/// focus), `FloatingGeometryCommands` (move/resize and the settle busy flag), `SplitHandles`,
/// `DragToSwap`, `SystemEventSources`, `SafetyRestorer` and `LayoutApplier`.
///
/// What stays here is the sequencing: which of those runs after which. The reconciliation pass and the
/// layer toggle both change membership and then have to lay out, repaint and re-focus in a fixed order,
/// so that order is the coordinator's job and nobody else's. The pass's own order lives in `SyncTick`, and
/// the coordinator implements `SyncTickRunner` so that order is testable without a desktop.
///
/// 什么时候跑这一趟不在这里：那是 `LayoutScheduler` 的事（事件只置脏，定时器每 0.3 秒查一次标记）。
/// 协调器只负责把两个闸门（结算中、拖拽中）与各路事件源接上去，以及在真正跑的时候按 `SyncTick`
/// 的顺序执行。事件源包括 `SystemEventSources`（应用、鼠标、Space、显示器）、`WindowObserving`
/// （AX 窗口事实快速路径）与 `SessionWindowSetObserving`（每秒全会话元数据兜底）。
///
/// Spec: `.scratch/standin-spaces/issues/07-event-driven-reconciliation.md`。
@MainActor
public final class TilingCoordinator: SyncTickRunner {

    private let model: WindowModel
    private let managed: ManagedWindows
    private let focus: FocusController
    private let geometry: FloatingGeometryCommands
    private let safety: SafetyRestorer
    private let splitHandles = SplitHandles()
    private let dragToSwap = DragToSwap()
    private var isSplitHandleDragging = false
    private var interactiveDragWindowIDs: Set<WindowID> = []
    private var interactiveFactSuppressionDeadline: CFAbsoluteTime = 0
    private var interactiveFactSuppressionHardDeadline: CFAbsoluteTime = 0

    /// 按住 `Option` 拖真实窗口换位的手势识别。
    ///
    /// 与 `dragToSwap` 并列而不是合并：后者拖的是我们自己的替身窗口（它的 `isDragging` 就是为那个语义
    /// 设计的），这里拖的是应用自己的窗口。两者共用同一次命中判定（`DragToSwap.containerUnder`）。
    private let modifierDragSwap = ModifierDragSwap()
    private let events: SystemEventSources

    /// 最近一次 `leftMouseDown` 那一刻的修饰键。替身窗口收到自己的本地鼠标事件后，
    /// 由这里取同一个按下时刻的判定，而不是在拖动过程中重新读当前键盘状态。
    private var pressedModifiers: KeyModifiers = []

    /// 窗口事实变化的推送口：出现了、移动了、改变了尺寸、消失了。
    private let observer: WindowObserving

    /// 全 session 窗口存在性与 on-screen 事实的轮询口。回调只允许置脏。
    private let sessionWindowSetObserver: any SessionWindowSetObserving

    /// 引擎读取系统事实的入口，布局与安全恢复都从这里读。
    private let desktop: DesktopReading

    /// 引擎改动真实窗口的唯一入口。
    private let writer: WindowWriting

    /// 失败与状态转移的报告口。本次只接上布局写入失败一条。
    private let diagnostics: DiagnosticsReporting

    /// The Visible Space set observed by the previous scheduled tick. A newly added Space needs the same
    /// full treatment even when the session-wide window set did not change.
    private var lastVisibleSpaces: VisibleSpaceSet?

    /// Layout configuration (padding, gap, spread, thresholds).
    public var config: LayoutConfig

    public private(set) var isEnabled: Bool = true

    /// Whether the daemon lifecycle has started this coordinator. Pausing keeps the scheduler and event
    /// sources alive, but a coordinator that has already been stopped must not restart session polling just
    /// because tiling is toggled back on.
    private var isRunning = false

    /// 决定"现在该不该跑一趟对账"的唯一地方。
    ///
    /// `lazy` 是因为它要回调 `self.syncWindows()`，而一路在 `init` 里装配时还不能捕获 self。测试拿它
    /// 手跑一趟节拍，代替真的等 0.3 秒。
    private(set) lazy var scheduler = LayoutScheduler { [weak self] in
        self?.syncWindows()
    }

    /// Production assembly: the real desktop, the real writer, and diagnostics forwarded to the unified log.
    ///
    /// 类别取 `"engine"`：这个装配点报的是引擎自己的事（切 Space、不变量破裂、写入被拒），而不是读数
    /// 或截图。`log show --predicate 'subsystem == "com.spool" AND category == "engine"'` 就能只看它们。
    public convenience init(config: LayoutConfig = .default) {
        self.init(
            config: config,
            desktop: SystemDesktop(),
            writer: SystemWindowWriter(),
            diagnostics: UnifiedLogDiagnostics(category: "engine"),
            standIns: nil,
            capture: SystemCapture(),
            observer: nil,
            eventSource: SystemEventSources(),
            proxyEventSource: nil,
            sessionWindowSetObserver: nil
        )
    }

    /// Injectable assembly, used by tests to drive the whole engine against a fake desktop.
    public convenience init(
        config: LayoutConfig,
        desktop: DesktopReading,
        writer: WindowWriting,
        diagnostics: DiagnosticsReporting,
        standIns: StandInPresenter? = nil,
        capture: Capture = SystemCapture(),
        observer: WindowObserving? = nil,
        sessionWindowSetObserver: SessionWindowSetObserving? = nil
    ) {
        self.init(
            config: config,
            desktop: desktop,
            writer: writer,
            diagnostics: diagnostics,
            standIns: standIns,
            capture: capture,
            observer: observer,
            eventSource: SystemEventSources(),
            proxyEventSource: nil,
            sessionWindowSetObserver: sessionWindowSetObserver
        )
    }

    /// Test assembly can replace the two event ports without widening their handlers on the coordinator.
    init(
        config: LayoutConfig,
        desktop: DesktopReading,
        writer: WindowWriting,
        diagnostics: DiagnosticsReporting,
        standIns: StandInPresenter?,
        capture: Capture,
        observer: WindowObserving?,
        eventSource: SystemEventSources,
        proxyEventSource: (any ProxyEventSource)?,
        sessionWindowSetObserver: SessionWindowSetObserving? = nil
    ) {
        let model = WindowModel(
            config: config,
            desktop: desktop,
            writer: writer,
            standIns: standIns,
            capture: capture,
            diagnostics: diagnostics
        )
        let managed = model.managed
        let focus = FocusController(
            trees: model.spaces,
            managed: managed,
            desktop: desktop,
            writer: writer,
            diagnostics: diagnostics
        )

        self.config = config
        self.desktop = desktop
        self.writer = writer
        self.diagnostics = diagnostics
        self.events = eventSource
        self.model = model
        self.managed = managed
        self.focus = focus
        self.geometry = FloatingGeometryCommands(desktop: desktop, writer: writer, diagnostics: diagnostics)
        self.safety = SafetyRestorer(managed: managed, desktop: desktop, writer: writer, diagnostics: diagnostics)
        self.observer = observer ?? SystemWindowObserver()
        self.sessionWindowSetObserver = sessionWindowSetObserver ?? SystemSessionWindowSetObserver()

        // The surfaces that report an action. Each closure is the one call the other side is not
        // allowed to make, because making it would mean reaching into private state.
        let proxyEvents: any ProxyEventSource = proxyEventSource ?? managed
        proxyEvents.onProxyEvent = { [weak self] event in
            self?.handleProxyEvent(event)
        }
        managed.onForget = { [weak self] _ in
            guard let self else { return }
            self.focus.recoverFocusIfFloatLost(config: self.config)
        }
        splitHandles.onRatioDelta = { [weak self] spaceID, splitID, index, delta, parentRect in
            self?.adjustSplitRatio(
                spaceID: spaceID,
                splitNodeID: splitID,
                leftIndex: index,
                delta: delta,
                parentRect: parentRect
            )
        }
        splitHandles.onDragStateChange = { [weak self] spaceID, isDragging in
            self?.setSplitHandleDragging(spaceID: spaceID, isDragging: isDragging)
        }
        splitHandles.onDragEnded = { [weak self] spaceID in
            self?.finishSplitHandleDrag(spaceID: spaceID)
        }
        dragToSwap.onSwapped = { [weak self] in
            self?.applyLayout()
        }
        events.onGesture = { [weak self] gesture in
            self?.handleGesture(gesture)
        }

        // 闸门由这两个类型自己开合，协调器只当中间人：让它们反向依赖调度器会把"什么时候跑"
        // 这份判断撒进两个与它无关的类型里。
        geometry.onSettlingChange = { [weak self] isSettling in
            self?.scheduler.setGate(.settling, open: !isSettling)
        }
        // 两个拖拽来源共用一个闸门，所以谁开合都去问一次"还有别人在拖吗"：各自直接按自己的
        // `isDragging` 开合，会让后松手的那一个把另一个还按着的闸门打开。
        dragToSwap.onDraggingChange = { [weak self] _ in
            self?.updateDraggingGate()
        }
        modifierDragSwap.onDraggingChange = { [weak self] _ in
            self?.updateDraggingGate()
        }
        modifierDragSwap.onNeedsLayout = { [weak self] in
            self?.scheduler.setNeedsLayout()
        }

        // 没有专属处理动作的系统事实只置脏，不直接触发对账：立刻跑会让自我写入的回声变成忙等，
        // 而延迟一趟的代价只是 0.3 秒。应用启动 / 退出与显示器变化走这条通道。
        events.onChange = { [weak self] in
            self?.scheduler.setNeedsLayout()
        }
        // 参数名与属性同名，这里必须写 `self.`：`observer` 此刻指的是那个可选的构造参数。
        self.observer.onChange = { [weak self] change in
            guard let self else { return }
            if self.suppressesOwnInteractiveWindowFact(change) {
                return
            }
            // 拖动期间"位置变了"不做任何事，也不许提前结束这次拖动：事实仍正常置脏，但纠正要等
            // 松手打开闸门后的下一趟。窗口消失是例外——它没得换了，闸门必须立刻放掉，否则后续所有对账都会被
            // 一扇永远关着的门挡住。替身拖动由 `DragToSwap` 记住真实来源；同一次本地 mouseDown 也会
            // 让未武装的 `ModifierDragSwap` 处于进行中，因此命中替身来源时两条状态要一起取消。
            if case .vanished(let windowID) = change {
                if self.dragToSwap.sourceWindowID == windowID {
                    self.dragToSwap.cancel()
                    self.modifierDragSwap.cancel()
                } else if windowID == self.modifierDragSwap.draggedWindowID {
                    self.modifierDragSwap.cancel()
                }
            }
            self.scheduler.setNeedsLayout()
        }
        // Session Window Set 是另一条事实源：一次非空差只置一次脏，不在这里执行对账。
        self.sessionWindowSetObserver.onChange = { [weak self] changes in
            guard let self else { return }
            let actionableChanges = changes.filter {
                !self.suppressesOwnInteractiveSessionChange($0)
            }
            guard !actionableChanges.isEmpty else { return }
            self.scheduler.setNeedsLayout()
        }
    }

    // MARK: - Classification

    /// Classifies a window into tiled / floating / ignored, reusing cached answers (§9.2, §9.7.6).
    internal func classify(
        id: WindowID,
        facts: WindowFacts,
        querySizeSettable: () -> Bool
    ) -> WindowClass {
        managed.classify(id: id, facts: facts, querySizeSettable: querySizeSettable)
    }

    internal func classify(_ window: LiveWindow) -> WindowClass {
        managed.classify(window)
    }

    /// Forgets every cached classification for a window that is gone. The focus fallback is not repeated
    /// here: `ManagedWindows.forget` reports the removal and the coordinator answers it there.
    internal func forget(_ windowID: WindowID) {
        managed.forget(windowID)
    }

    // MARK: - Public state

    /// The current Space's container tree. Assigning replaces it for the current Space only.
    public var tree: ContainerTree {
        get { model.tree }
        set { model.replaceTree(newValue) }
    }

    /// The floating layer for the active Space (`.scratch/floating-layer/spec.md` §1, §9.7.3).
    public var floatingLayer: FloatingLayer { managed.floatingLayer }

    /// The single source of truth for which layer holds focus (§9.7.3).
    public internal(set) var focusOwner: FocusOwner {
        get { focus.owner }
        set { focus.setOwner(newValue) }
    }

    /// Cached classification, read-only here; `ManagedWindows` is the only writer (§9.2 细则 2).
    internal var classCache: [WindowID: WindowClass] { managed.classCache }
    internal var sizeSettableCache: [WindowID: Bool] { managed.sizeSettableCache }
    internal var subroleCache: [WindowID: String?] { managed.subroleCache }

    /// Set while a floating geometry command polls for its read-back. The poll pumps the run loop, so
    /// the sync tick must not run then: it could classify or move windows mid-command.
    public internal(set) var isApplyingFloatingGeometry: Bool {
        get { geometry.isSettling }
        set { geometry.overrideSettling(newValue) }
    }

    internal var pendingFocusCheck: Bool { geometry.pendingFocusCheck }
    internal var pendingFocusCheckFromClick: Bool { geometry.pendingFocusCheckFromClick }

    /// The usable desktop area in Screen Top-Left coordinates, excluding Dock and Menu Bar.
    public var currentScreenBounds: Rect { screenGeometry.visibleFrame }

    /// The display the engine is working on, plus the AppKit flip constant for our own overlays.
    private var screenGeometry: ScreenGeometry {
        ScreenGeometry.target(in: desktop.displays())
    }

    /// Whether focus currently rests on a floating window.
    public var isFocusFloating: Bool { focus.isFloating }

    /// Internal observability for the bounded constraint-refresh loop.
    var needsConstraintRetry: Bool { managed.needsConstraintRetry }

    /// The tiling container that holds focus, ignoring the floating layer.
    public var focusedTiledNode: ContainerNode? { model.tree.focusedNode }

    /// The window that holds focus, whichever layer it lives in. Use this rather than
    /// `tree.focusedWindowID`, which only answers for the Container Tree.
    public var focusedWindowID: WindowID? { focus.focusedWindowID }

    public var isCurrentSpaceFullScreen: Bool { focus.isCurrentSpaceFullScreen }

    // MARK: - Overlay callbacks

    /// Translates a proxy interaction into the command the user meant.
    private func handleProxyEvent(_ event: ManagedWindows.ProxyEvent) {
        switch event {
        case .clicked(let windowID):
            // Deliberately not guarded by the settle gate: the pre-split handler was not guarded either.
            guard focus.adoptProxyClick(windowID) else { return }
            // The proxy is already on screen: the pass that created it presented it. Clicking it only
            // moves focus, so there is no second presentation here.
            focus.presentAdopted(windowID, config: config)

        case .dragged(let windowID, let cursor):
            dragToSwap.dragChanged(
                sourceWinID: windowID,
                cursor: cursor,
                in: model.tree,
                geometry: screenGeometry,
                armed: pressedModifiers == [.option]
            )

        case .dropRequested(let windowID, let cursor):
            dragToSwap.dragEnded(
                sourceWinID: windowID,
                cursor: cursor,
                in: model.tree,
                geometry: screenGeometry
            )
        }
    }

    /// Translates an OS event into the handler it belongs to.
    ///
    /// 不再对“发生了一个手势”无差别置脏：拖动边缘只负责闸门开合，真实窗口移动由
    /// `WindowFactChange` 置脏，真正换树时由 `ModifierDragSwap` 明确请求一趟。应用激活与 Space
    /// 切换确实改变了后续对账要读的输入，所以由各自的事件分支保留置脏理由。
    private func handleGesture(_ gesture: UserGesture) {
        switch gesture {
        case .appActivated:
            // 应用切换会改变焦点与窗口层序，下一趟对账必须重新读到这些输入。
            scheduler.setNeedsLayout()
            checkAndUpdateFocus()

        case .mouseDown(let modifiers):
            // 替身拖动与真实窗口拖动必须看同一个按下时刻。先记下它，再由两条路径各自消费。
            pressedModifiers = modifiers
            // 先做按下时的焦点反应（与 07 号一致），再试着手势识别：识别武装了就关闸门，从这一行
            // 之后到松手之前一趟对账都不会跑。按下本身不新增 Dirty Mark。
            focus.checkAndUpdateFocusAfterClick(config: config)
            handleMouseDown(modifiers: modifiers)

        case .mouseUp:
            // 没有拖动在进行时连光标都不读：松手这件事本身不要求对账，真实移动仍由窗口事实负责。
            defer { pressedModifiers = [] }
            guard modifierDragSwap.isDragging else { break }
            modifierDragSwap.mouseUp(
                cursor: desktop.pointerLocation(),
                in: model.tree,
                geometry: screenGeometry
            )

        case .spaceChanged:
            // 切 Space 本身就是一趟对账的第一步（`syncWindows` 开头就查这个），所以这里不直接跑：
            // 先留下脏标记，让下一个节拍按正常顺序做完"退场 → 换树 → 布局"。
            scheduler.setNeedsLayout()
        }
    }

    /// 左键按下：只有按下那一刻恰好只带 `Option` 才可能是换位手势。
    ///
    /// 修饰键的判断放在 `ModifierDragSwap` 里。这里只把层序反查交给同一个类型：即使最终未武装，
    /// 它也要记下拖动来源，才能在窗口消失时释放共用闸门。
    private func handleMouseDown(modifiers: KeyModifiers) {
        modifierDragSwap.mouseDown(
            modifiers: modifiers,
            windowUnderCursor: { [weak self] in
                guard let self else { return nil }
                return self.tiledWindowUnderCursor(at: self.desktop.pointerLocation())
            }
        )
    }

    /// 层序里最靠前的那个**属于容器树**的窗口。
    ///
    /// 用容器树的成员集合而不是分类缓存：能换位的前提是它是树里的一个叶容器，不在树里的窗口即使被
    /// 反查到也无处可换。Spool 自己的替身、覆盖层与浮动窗口都自然不在树里，所以拖替身仍然只走
    /// `DragToSwap` 那条原有路径，两条手势不会互相抢。
    ///
    private func tiledWindowUnderCursor(at point: Point) -> WindowID? {
        for windowID in desktop.windowIDs(at: point) where model.tree.contains(windowID: windowID) {
            return windowID
        }
        return nil
    }

    /// 把"有没有拖拽正在进行"折算成闸门。
    private func updateDraggingGate() {
        scheduler.setGate(
            .dragging,
            open: !(dragToSwap.isDragging || modifierDragSwap.isDragging || isSplitHandleDragging)
        )
    }

    /// Opens/closes the split-drag gate and remembers which window facts are echoes of our own interactive writes.
    func setSplitHandleDragging(spaceID: SpaceID, isDragging: Bool) {
        isSplitHandleDragging = isDragging
        if isDragging {
            interactiveDragWindowIDs = Set(model.spaces.tree(forSpace: spaceID)?.allWindowIDs ?? [])
            interactiveFactSuppressionDeadline = .greatestFiniteMagnitude
            interactiveFactSuppressionHardDeadline = .greatestFiniteMagnitude
        } else {
            writer.endInteractiveResize()
            // AX can deliver resize/move notifications a little after mouse-up. Do not turn those echoes into a
            // full readback pass that freezes the cursor behind a spinner.
            let now = CFAbsoluteTimeGetCurrent()
            interactiveFactSuppressionDeadline = now + 1.0
            interactiveFactSuppressionHardDeadline = now + 3.0
        }
        updateDraggingGate()
    }

    private func suppressesOwnInteractiveWindowFact(_ change: WindowFactChange) -> Bool {
        let windowID: WindowID
        switch change {
        case .moved(let id), .resized(let id):
            windowID = id
        default:
            return false
        }
        guard interactiveDragWindowIDs.contains(windowID) else { return false }
        if isSplitHandleDragging { return true }

        let now = CFAbsoluteTimeGetCurrent()
        guard now < interactiveFactSuppressionDeadline,
              now < interactiveFactSuppressionHardDeadline else {
            interactiveDragWindowIDs.removeAll()
            return false
        }
        interactiveFactSuppressionDeadline = min(
            interactiveFactSuppressionHardDeadline,
            now + 1.0
        )
        return true
    }

    private func suppressesOwnInteractiveSessionChange(_ change: SessionWindowSetChange) -> Bool {
        guard case .onScreenChanged(let windowID, _) = change,
              interactiveDragWindowIDs.contains(windowID) else {
            return false
        }
        if isSplitHandleDragging { return true }

        let now = CFAbsoluteTimeGetCurrent()
        guard now < interactiveFactSuppressionDeadline,
              now < interactiveFactSuppressionHardDeadline else {
            return false
        }
        interactiveFactSuppressionDeadline = min(
            interactiveFactSuppressionHardDeadline,
            now + 1.0
        )
        return true
    }

    private func adjustSplitRatio(
        spaceID: SpaceID,
        splitNodeID: UUID,
        leftIndex: Int,
        delta: Double,
        parentRect: Rect
    ) {
        guard let tree = model.spaces.tree(forSpace: spaceID) else { return }
        tree.adjustRatio(
            splitNodeID: splitNodeID,
            leftIndex: leftIndex,
            delta: delta,
            minSize: config.minContainerSize,
            parentRect: parentRect
        )
        updateSplitHandlePreview(spaceID: spaceID)
    }

    /// Drag-time preview: tree, handle and focus bubble only. Managed windows are deliberately untouched.
    func updateSplitHandlePreview(spaceID: SpaceID) {
        guard isEnabled else { return }
        let displays = desktop.displays()
        guard let visibleSpace = VisibleSpaceSet(displays: displays).spaces.first(where: {
            $0.spaceID == spaceID
        }), let tree = model.spaces.tree(forSpace: spaceID) else {
            return
        }
        let geometry = ScreenGeometry(
            display: visibleSpace.display,
            appKitFlipHeight: ScreenGeometry.target(in: displays).appKitFlipHeight
        )
        splitHandles.update(
            space: SplitHandleSpaceLayout(
                spaceID: spaceID,
                root: tree.root,
                layouts: tree.computeLayout(in: geometry.visibleFrame),
                geometry: geometry
            ),
            config: config
        )
        if spaceID == model.spaces.currentSpaceID {
            focus.updateBackdrop(config: config)
        }
    }

    /// Mouse-up landing: one interactive layout for the dragged Space, with the dragging gate still closed.
    func finishSplitHandleDrag(spaceID: SpaceID) {
        guard isEnabled, let tree = model.spaces.tree(forSpace: spaceID) else { return }
        writer.beginInteractiveResize(tree.allWindowIDs)
        applyInteractiveLayout(spaceID: spaceID)
    }

    /// The mouse-up landing path: one visible Space, no readback. Drag-time callers use the preview-only method
    /// above; this method is the only part that writes managed windows during a split-handle gesture.
    func applyInteractiveLayout(spaceID: SpaceID) {
        guard isEnabled else { return }
        let displays = desktop.displays()
        guard let visibleSpace = VisibleSpaceSet(displays: displays).spaces.first(where: {
            $0.spaceID == spaceID
        }), let tree = model.spaces.tree(forSpace: spaceID) else {
            return
        }
        let geometry = ScreenGeometry(
            display: visibleSpace.display,
            appKitFlipHeight: ScreenGeometry.target(in: displays).appKitFlipHeight
        )
        let layouts = tree.computeLayout(in: geometry.visibleFrame)
        splitHandles.update(
            space: SplitHandleSpaceLayout(
                spaceID: spaceID,
                root: tree.root,
                layouts: layouts,
                geometry: geometry
            ),
            config: config
        )

        managed.beginLayoutPass()
        LayoutApplier.apply(
            tree: tree,
            managed: managed,
            config: config,
            geometry: geometry,
            desktop: desktop,
            writer: writer,
            diagnostics: diagnostics,
            interactive: true
        )

        if managed.needsConstraintRetry {
            scheduler.setNeedsLayout()
        }
        if spaceID == model.spaces.currentSpaceID {
            focus.updateBackdrop(config: config)
        }
    }
    // MARK: - Lifecycle

    /// Starts the coordinator: orphan rescue, initial layout, snapshot worker, the reconciliation tick,
    /// the event sources, and the window observers.
    public func start() {
        guard isEnabled else { return }
        isRunning = true

        orphanRescue()                      // pull back windows parked by a previous run (§5.5)
        retileAll()                         // initial dwindle layout (§5.3)
        managed.startProxyCapture()         // background snapshot worker

        // 对账节拍的起停是生命周期事件：日志里"引擎什么时候在工作"只有这一处能答。
        diagnostics.lifecycle("reconciliation tick started")

        // 起始状态是脏的：`retileAll()` 刚建了一棵树，第一趟要把窗口真的摆上去。之后每一步都由
        // 事件置脏，定时器只负责在脏的时候跑。
        scheduler.setNeedsLayout()
        scheduler.start()

        events.start()                      // app switch, window click, screen and app changes
        observer.start()                    // AX fast path: appeared, moved, resized, vanished
        sessionWindowSetObserver.start()    // Session Window Set: 1s metadata fallback
    }

    /// Stops gracefully, restoring parked windows to visible screen bounds.
    ///
    /// Dependency order: the tick, the event sources and the observers stop first so nothing can re-enter,
    /// then the snapshot worker, then the window restore, then the overlay windows.
    ///
    /// `alreadyRestored` 存在是因为复原**只能跑一次**：`spool quit` 的 RPC 分支必须先拿到"几个没回来"
    /// 才能应答，而应答之后 `stop()` 还要再收一次尾。第二次复原除了多等最多 3 × 0.3s，还会为同一个
    /// 窗口再报一条 `error`——同一个失败被报两遍，日志里就分不清是一扇窗回不来还是两扇。
    /// 传进来的那个数字就是第一次的结果；`nil` 表示还没跑过（信号退出走这条），这里自己跑。
    @discardableResult
    public func stop(alreadyRestored: Int? = nil) -> Int {
        diagnostics.lifecycle("reconciliation tick stopped")
        isRunning = false

        scheduler.stop()

        events.stop()
        observer.stop()
        sessionWindowSetObserver.stop()

        managed.stopProxyCapture()

        let unrestored = alreadyRestored ?? safety.gracefulRestore()   // graceful restore (§5.5)
        reportUnrestored(unrestored)
        focus.hideAllBackdrops()

        // 停用发生在一次拖动的中间时闸门必须放掉：重新启用会复用同一个调度器，一扇关着的门会让它
        // 从此不跑任何一趟。两个拖动来源都要取消，否则只要另一个仍记为拖动中，开闸条件就永远不成立。
        dragToSwap.cancel()
        modifierDragSwap.cancel()

        managed.discardAllProxies()
        splitHandles.removeAll()

        return unrestored
    }

    public func toggleEnabled() {
        isEnabled.toggle()
        focus.setEnabled(isEnabled)
        if isEnabled {
            // Restore the tree from current facts before polling starts again; otherwise the first poll could
            // race a stale tree and turn a user-visible resume into two conflicting reconciliation passes.
            retileAll()
            if isRunning {
                sessionWindowSetObserver.start()
            }
        } else {
            // Pause must stop the fact source even though AX/Space event wiring remains installed. The scheduler
            // still owns the disabled outcome for requests; this only stops new session-wide dirty marks.
            sessionWindowSetObserver.stop()
            reportUnrestored(safety.gracefulRestore())
            focus.hideAllBackdrops()
            managed.hideAllProxies()
            splitHandles.hideAll()
        }
    }

    // MARK: - Manual Reconcile

    /// 请求一趟完整的 `Reconcile / Sync Tick`。
    ///
    /// 这里不判断闸门或暂停状态：`LayoutScheduler` 是“此刻能不能跑”的唯一决定者。两扇闸门全开时
    /// 请求在返回前完成对账；任一闸门关闭时保留幂等 dirty mark 并返回 `queued`；平铺暂停时返回
    /// `disabled` 且不新增欠账。整个路径不调用 `retileAll()`，所以已有树、槽位与比例不会被打散。
    public func requestReconcile() -> ReconcileOutcome {
        scheduler.requestReconcile(isTilingEnabled: isEnabled) { [weak self] in
            // 定时路径可能已经对某个窗口停手；用户显式请求必须给它一次新的尝试机会。
            self?.managed.retryAllUnconfirmedLayouts()
        }
    }

    // MARK: - Window management

    /// Rebuilds the active Space's tree from scratch.
    ///
    /// 只供启动与重新启用这些生命周期入口在模块内调用。用户的手工恢复入口是
    /// `requestReconcile()`；把它降为 internal，避免 daemon 或其他模块再次把它
    /// 包装成会打散现有布局的用户命令。
    func retileAll() {
        guard isEnabled else { return }
        model.retile()
        applyLayout()
    }

    /// Handles switching between macOS Spaces, preserving one layout per space.
    public func handleSpaceChanged() {
        guard adoptPendingSpace(applyLayoutImmediately: true) else { return }

        // 直接调用方只完成了换树与第一趟布局；成员对账、浮动焦点修复和焦点复查留给下一趟。
        scheduler.setNeedsLayout()
    }

    /// Adopts the Space the desktop now reports, if it differs from the engine's current one.
    ///
    /// `syncWindows` passes `false` because the SyncTick it is about to run includes the layout. The
    /// public event entry passes `true` to preserve its two-stage behavior.
    @discardableResult
    private func adoptPendingSpace(applyLayoutImmediately: Bool) -> Bool {
        guard isEnabled else { return false }
        guard let newSpaceID = model.pendingSpaceChange() else { return false }

        // 切 Space 是用户看得见的状态转移：旧树退场、新树登场。类别按层划分时它属引擎事件。
        diagnostics.stateTransition("space changed", fields: [DiagnosticField.space: "\(newSpaceID.rawValue)"])

        // 替身是绑定到所属 Space 的 `.transient` 窗口；切走时保留它们，系统才能随 Space 一起隐藏，
        // 切回来时立即复用。气泡同理，每个 Space 各有一个窗口，切换时不能先 hide 再 show。成员对账
        // 仍负责在窗口关闭或迁移后销毁替身，不能在换树时一律销毁。
        model.adoptSpace(newSpaceID, config: config)

        if applyLayoutImmediately {
            applyLayout()
        }
        return true
    }

    /// 一趟对账：Space 切换、成员对账，然后是 `SyncTick` 列出的那几步。
    ///
    /// 只有 `LayoutScheduler` 会调它，所以"什么时候跑"的判据全在那边：闸门（结算中、拖拽中）与
    /// 脏标记都由调度器把关，这里不再重复判断，否则同一条规则会有两份、还能漂移。
    private func syncWindows() {
        guard isEnabled else { return }

        // 1. Adopt a newly active Space. This is the first step of the same tick, not an early return:
        // membership reconciliation and SyncTick still have to finish before the scheduler may report `ran`.
        if model.pendingSpaceChange() != nil {
            adoptPendingSpace(applyLayoutImmediately: false)
        }

        // 2. Resolve the Visible Space topology once for this tick. A Space entering the set, a display
        // changing its current Space, or an owner display/frame changing is a full-reconcile reason even when
        // the session-wide window set is unchanged.
        let displays = desktop.displays()
        let visibleSpaces = VisibleSpaceSet(displays: displays)
        let visibleTopologyChanged = lastVisibleSpaces.map { $0 != visibleSpaces } ?? true
        lastVisibleSpaces = visibleSpaces

        // 3. Global membership reconciliation runs for every Known Space. Visible Spaces additionally get
        // the complete layout/Sync Tick path below; invisible Spaces stop at this in-memory pass.
        let membershipChanged = model.reconcileMembership(
            visibleSpaces: visibleSpaces,
            displays: displays
        )
        let fullReconcileNeeded = membershipChanged || visibleTopologyChanged

        // 兜底：这一趟枚举到的纳管窗口属于哪些应用，就确认那些应用都在被观测。通知可能漏报，也可能是
        // 上一轮建立失败了——漏掉一条的后果是"那个应用的窗口被挪走后永远不纠正"，而且完全无声。
        // 枚举结果刚刚拿到，pid 是顺手带出来的，不为这件事再扫一遍全量窗口。
        observeManagedApplications()

        // A float can leave the layer mid-tick; focus must not stay on a window that is no longer managed.
        focus.recoverFocusIfFloatLost(config: config)

        SyncTick.run(afterReconciling: fullReconcileNeeded, on: self)
    }

    /// 确认纳管窗口所属的应用都在被观测，建立失败的记一条 `error`。
    ///
    /// 只在失败**开始**时报一次：一个已经把权限收回去的应用会在每一趟对账里失败，每趟一条 `error`
    /// 会把日志刷满，反而看不见别的失败。恢复时也不报——成功是默认状态，没有要人做决定的信息。
    private func observeManagedApplications() {
        for failure in observer.observeApplications(model.managedProcesses) {
            diagnostics.report(
                DiagnosticEvent(
                    level: .error,
                    message: "window observation could not be established",
                    fields: [
                        DiagnosticField.pid: "\(failure.pid.rawValue)",
                        DiagnosticField.reason: failure.reason,
                    ]
                )
            )
        }
    }

    /// Applies container geometry to every Visible Space, then redraws the active Space's overlays.
    ///
    /// Each Visible Space uses the `visibleFrame` of the display that Desktop Reading says currently shows
    /// it. Invisible Known Spaces never enter this loop.
    ///
    /// Guarded here, not in `LayoutApplier`: a paused engine must move nothing, and `spool swap` reaches this
    /// while paused.
    public func applyLayout() {
        guard isEnabled else { return }
        let displays = desktop.displays()
        let visibleSpaces = VisibleSpaceSet(displays: displays)
        let activeGeometry = ScreenGeometry.target(in: displays)
        let layoutSpaces = visibleSpaces.spaces.isEmpty
            ? [
                VisibleSpace(
                    spaceID: model.spaces.currentSpaceID,
                    display: activeGeometry.display
                ),
            ]
            : visibleSpaces.spaces

        managed.beginLayoutPass()
        var splitHandleSpaces: [SplitHandleSpaceLayout] = []
        for visibleSpace in layoutSpaces {
            guard let tree = model.spaces.tree(forSpace: visibleSpace.spaceID) else { continue }
            let geometry = ScreenGeometry(
                display: visibleSpace.display,
                appKitFlipHeight: activeGeometry.appKitFlipHeight
            )
            let layouts = LayoutApplier.apply(
                tree: tree,
                managed: managed,
                config: config,
                geometry: geometry,
                desktop: desktop,
                writer: writer,
                diagnostics: diagnostics
            )
            splitHandleSpaces.append(
                SplitHandleSpaceLayout(
                    spaceID: visibleSpace.spaceID,
                    root: tree.root,
                    layouts: layouts,
                    geometry: geometry
                )
            )
        }

        if managed.needsConstraintRetry {
            scheduler.setNeedsLayout()
        }

        focus.updateBackdrop(config: config)
        splitHandles.update(
            spaces: splitHandleSpaces,
            config: config
        )
    }

    /// Re-checks which window the OS has focused and adopts it if the layers disagree.
    public func checkAndUpdateFocus(fromClick: Bool = false) {
        if geometry.isSettling {
            geometry.deferFocusCheck(fromClick: fromClick)
            return
        }
        // Whatever was deferred is answered by this run, so clear it before the enabled guard, exactly where
        // the pre-split code cleared it.
        geometry.acknowledgeDeferredFocusCheck()

        guard isEnabled else { return }
        focus.checkAndUpdateFocus(fromClick: fromClick, config: config)
    }

    /// Redraws the focus bubble.
    public func updateFocusBackdrop() {
        focus.updateBackdrop(config: config)
    }

    // MARK: - Focus commands

    public func focusLeft() { guarded { focus.focusLeft(config: config) } }
    public func focusRight() { guarded { focus.focusRight(config: config) } }
    public func focusUp() { guarded { focus.focusUp(config: config) } }
    public func focusDown() { guarded { focus.focusDown(config: config) } }
    public func focusNext() { guarded { focus.focusNext(config: config) } }
    public func focusPrev() { guarded { focus.focusPrev(config: config) } }
    public func focusParent() { guarded { focus.focusParent(config: config) } }
    public func focusChild() { guarded { focus.focusChild(config: config) } }
    public func focusFloating() { guarded { focus.focusFloating(config: config) } }
    public func focusTiling() { guarded { focus.focusTiling(config: config) } }

    /// Runs a command unless a floating geometry write is in flight: the settle poll pumps the run loop, so
    /// the command would interleave with a write that has not read its verdict yet.
    private func guarded(_ command: () -> Void) {
        guard !geometry.isSettling else { return }
        command()
    }

    // MARK: - Layer toggling and floating geometry

    /// Moves the focused window between the Container Tree and the floating layer (§9.7.6).
    ///
    /// The directions do not share a tail: floating → tiling hands focus to the node the tree just
    /// installed; tiling → floating raises the float afterwards. Both then lay out and repaint.
    @discardableResult
    public func toggleFloating() -> WindowClass? {
        guard !geometry.isSettling else { return nil }
        guard let move = model.toggleFloating(focusedAt: focus.owner) else { return nil }

        switch move {
        case .becameTiled(let nodeID):
            // 进出浮动层是用户看得见的转移：窗口换了一整套几何规则。
            diagnostics.stateTransition(
                "window left the floating layer",
                fields: nodeID.map { ["container": $0.uuidString] } ?? [:]
            )
            focus.claimTilingFocus(nodeID: nodeID)
            applyLayout()
            focus.syncSystemFocus()
            return .tiled

        case .becameFloating(let windowID):
            diagnostics.stateTransition(
                "window joined the floating layer",
                fields: [DiagnosticField.window: "\(windowID.rawValue)"]
            )
            focus.setFloatingOwner(windowID)
            applyLayout()
            focus.syncSystemFocus()
            focus.raiseFloatingWindows()
            return .floating
        }
    }

    /// Moves the focused float by one step. Silent when nothing can move (§9.4).
    @discardableResult
    public func moveFloating(_ direction: Direction) -> GeometryOutcome? {
        guard !geometry.isSettling else { return nil }
        let outcome = geometry.move(direction, windowID: focus.floatingWindowID)
        runDeferredFocusCheck()
        return outcome
    }

    /// Resizes the focused float by one step. Silent when nothing can resize (§9.4).
    @discardableResult
    public func resizeFloating(_ direction: Direction) -> GeometryOutcome? {
        guard !geometry.isSettling else { return nil }
        let outcome = geometry.resize(direction, windowID: focus.floatingWindowID)
        runDeferredFocusCheck()
        return outcome
    }

    /// Re-runs the focus check a geometry command had to defer.
    ///
    /// It runs right after the settle poll rather than at the next tick, because the pre-split code ran it
    /// from inside the poll's `defer`: a caller must never observe a finished settle that left a focus check
    /// outstanding.
    private func runDeferredFocusCheck() {
        guard let fromClick = geometry.takeDeferredFocusCheck() else { return }
        checkAndUpdateFocus(fromClick: fromClick)
    }

    // MARK: - Safety

    /// Orphan Rescue: restores windows left offscreen by a previous abnormal shutdown.
    ///
    /// 返回值原样来自 `SafetyRestorer`：协调器不做解释，也不在这里决定"算不算成功" —— 那是命令
    /// 行的事，而它只能通过这条返回值知道真相。
    @discardableResult
    public func orphanRescue() -> RescueOutcome {
        safety.orphanRescue()
    }

    /// Graceful Restore: moves all parked offscreen windows back into visible bounds.
    ///
    /// 返回没能复原的窗口数。命令行可以在 `quit` 之前调一次它拿到这个数——退出路径上的
    /// `stop()` 会自己再复原一次，而那时进程已经在退出、没有回报对象了。
    @discardableResult
    public func gracefulRestore() -> Int {
        safety.gracefulRestore()
    }

    /// 复原之后把差额报出来：`SafetyRestorer` 已经逐窗口报过 `error`，这里补的是"总共几个没回来"。
    ///
    /// 一条汇总比 N 条窗口级诊断更容易在日志里被看见，而用户的下一步（"还有窗口在屏外"）取决于
    /// 这个总数。全复原时不报：正常退出不该产生任何诊断噪音。
    private func reportUnrestored(_ unrestored: Int) {
        guard unrestored > 0 else { return }
        diagnostics.report(
            DiagnosticEvent(
                level: .error,
                message: "graceful restore incomplete",
                fields: [DiagnosticField.reason: "\(unrestored) window(s) stayed offscreen"]
            )
        )
    }
}
