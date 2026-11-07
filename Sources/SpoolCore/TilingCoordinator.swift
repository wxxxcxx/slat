import SpoolKit
import AppKit

/// Main runtime coordinator for the Spool window manager application.
///
/// Implements DESIGN_SPEC.md architecture: container tree geometry, Four-State window rendering, UI
/// overlays, and crash safety.
///
/// This type is the assembly point and the public surface, not the implementation. Each
/// responsibility it used to carry inline now has its own type, wired together in one `init`:
/// `WindowModel` (Spaces, trees, membership, reconciliation, layer toggle), `ManagedWindows`
/// (classification caches, proxies, snapshots), `FocusController` (focus owner, commands, backdrop, OS
/// focus), `FloatingGeometryCommands` (move/resize and the settle busy flag), `SplitHandles`,
/// `DragToSwap`, `SystemEventSources`, `SafetyRestorer` and `LayoutApplier`.
///
/// What stays here is the sequencing: which of those runs after which. The 0.3s tick and the layer
/// toggle both change membership and then have to lay out, repaint and re-focus in a fixed order, so
/// that order is the coordinator's job and nobody else's.
@MainActor
public final class TilingCoordinator {

    private let model: WindowModel
    private let managed: ManagedWindows
    private let focus: FocusController
    private let geometry: FloatingGeometryCommands
    private let safety: SafetyRestorer
    private let splitHandles = SplitHandles()
    private let dragToSwap = DragToSwap()
    private let events = SystemEventSources()

    /// Layout configuration (padding, gap, spread, thresholds).
    public var config: LayoutConfig

    public private(set) var isEnabled: Bool = true

    /// Drives the 0.3s reconciliation tick.
    private var syncTimer: Timer?

    public init(config: LayoutConfig = .default) {
        let model = WindowModel(config: config)
        let managed = model.managed
        let focus = FocusController(trees: model.spaces, managed: managed)

        self.config = config
        self.model = model
        self.managed = managed
        self.focus = focus
        self.geometry = FloatingGeometryCommands()
        self.safety = SafetyRestorer(managed: managed)

        // The four surfaces that report an action. Each closure is the one call the other side is not
        // allowed to make, because making it would mean reaching into private state.
        managed.onProxyEvent = { [weak self] event in
            self?.handleProxyEvent(event)
        }
        managed.onForget = { [weak self] _ in
            self?.fallBackFromLostFloat()
        }
        splitHandles.onRatioDelta = { [weak self] splitID, index, delta, parentRect in
            self?.adjustSplitRatio(splitNodeID: splitID, leftIndex: index, delta: delta, parentRect: parentRect)
        }
        dragToSwap.onSwapped = { [weak self] in
            self?.applyLayout()
        }
        events.onGesture = { [weak self] gesture in
            self?.handleGesture(gesture)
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

    internal func classify(_ window: Window) -> WindowClass {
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

    /// The floating layer for the active Space (`docs/I3_FLOATING_WINDOWS.md` §9.1, §9.7.3).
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
    public var currentScreenBounds: Rect { ScreenBounds.current }

    /// Whether focus currently rests on a floating window.
    public var isFocusFloating: Bool { focus.isFloating }

    /// The tiling container that holds focus, ignoring the floating layer.
    public var focusedTiledNode: ContainerNode? { model.tree.focusedNode }

    /// The window that holds focus, whichever layer it lives in. Use this rather than
    /// `tree.focusedWindowID`, which only answers for the tiling tree.
    public var focusedWindowID: WindowID? { focus.focusedWindowID }

    public var isCurrentSpaceFullScreen: Bool { focus.isCurrentSpaceFullScreen }

    /// Hands focus to a surviving float, or back to the tiling tree, when the focused float left the layer
    /// (§9.7.3).
    private func fallBackFromLostFloat() {
        guard let lost = focus.floatingWindowID,
              !managed.floatingLayer.order.contains(lost) else {
            return
        }
        focus.recoverFromLostFloat(
            survivorsRemain: !managed.floatingLayer.isEmpty,
            config: config
        )
    }

    // MARK: - Overlay callbacks

    /// Translates a proxy interaction into the command the user meant.
    private func handleProxyEvent(_ event: ManagedWindows.ProxyEvent) {
        switch event {
        case .clicked(let windowID):
            // Deliberately not guarded by the settle gate: the pre-split handler was not guarded either.
            guard focus.adoptProxyClick(windowID) else { return }
            managed.existingProxy(for: windowID)?.orderFront(nil)
            focus.presentAdopted(windowID, config: config)

        case .dragged(let windowID, let cursor):
            dragToSwap.dragChanged(sourceWinID: windowID, cursor: cursor, in: model.tree)

        case .dropRequested(let windowID, let cursor):
            dragToSwap.dragEnded(sourceWinID: windowID, cursor: cursor, in: model.tree)
        }
    }

    /// Translates an OS event into the handler it belongs to.
    private func handleGesture(_ gesture: UserGesture) {
        switch gesture {
        case .appActivated:
            checkAndUpdateFocus()
        case .mouseClicked:
            focus.checkAndUpdateFocusAfterClick(config: config)
        case .spaceChanged:
            handleSpaceChanged()
        }
    }

    private func adjustSplitRatio(splitNodeID: UUID, leftIndex: Int, delta: Double, parentRect: Rect) {
        model.tree.adjustRatio(
            splitNodeID: splitNodeID,
            leftIndex: leftIndex,
            delta: delta,
            minSize: config.minContainerSize,
            parentRect: parentRect
        )
        applyLayout()
    }
    // MARK: - Lifecycle

    /// Starts the coordinator: orphan rescue, initial layout, snapshot worker, sync tick, event sources.
    public func start() {
        guard isEnabled else { return }

        // 1. Orphan Rescue (DESIGN_SPEC.md §5.5): pull back any windows left offscreen from previous runs
        orphanRescue()

        // 2. Initial Active Z-Order Spiral / Dwindle Layout (DESIGN_SPEC.md §5.3)
        retileAll()

        // 3. Start the background snapshot worker
        managed.startProxyCapture()

        // 4. Start periodic sync for window state detection
        syncTimer = Timer.scheduledTimer(withTimeInterval: 0.3, repeats: true) { [weak self] _ in
            Task { @MainActor [weak self] in
                self?.syncWindows()
            }
        }

        // 5. Setup immediate focus observation (app switch and window click)
        events.start()
    }

    /// Stops gracefully, restoring parked windows to visible screen bounds.
    ///
    /// Dependency order: the timer and event sources stop first so nothing can re-enter, then the snapshot
    /// worker, then the window restore, then the overlay windows.
    public func stop() {
        syncTimer?.invalidate()
        syncTimer = nil

        events.stop()

        managed.stopProxyCapture()

        // Graceful Restore (DESIGN_SPEC.md §5.5)
        safety.gracefulRestore()

        // Hide all UI overlays
        focus.hideBackdrop()
        dragToSwap.hideOverlay()

        managed.discardAllProxies()
        splitHandles.removeAll()
    }

    public func toggleEnabled() {
        isEnabled.toggle()
        if isEnabled {
            retileAll()
        } else {
            safety.gracefulRestore()
            focus.hideBackdrop()
            managed.hideAllProxies()
            splitHandles.hideAll()
        }
    }

    // MARK: - Window management

    /// Re-scans visible windows and rebuilds the active Space's tree from scratch.
    public func retileAll() {
        guard isEnabled else { return }
        model.retile()
        applyLayout()
    }

    /// Handles switching between macOS Spaces, preserving one layout per space.
    public func handleSpaceChanged() {
        guard isEnabled else { return }
        guard let newSpaceID = model.pendingSpaceChange() else { return }

        // Hide focus backdrop on space transition
        focus.hideBackdrop()

        model.adoptSpace(newSpaceID, config: config)

        applyLayout()
        syncWindows()
    }

    private func syncWindows() {
        guard isEnabled, !dragToSwap.isDragging, !geometry.isSettling else { return }

        // 1. Detect if the active Space changed
        if model.pendingSpaceChange() != nil {
            handleSpaceChanged()
            return
        }

        // 2. Reconcile membership, then either lay out or just re-check who has focus.
        let membershipChanged = model.reconcileMembership()

        // If the focused float just became unmanageable or no longer exists in the layer, fall back to
        // a surviving float if available, otherwise hand focus back to the tiling tree.
        fallBackFromLostFloat()

        if membershipChanged {
            applyLayout()
        } else {
            checkAndUpdateFocus()
        }
    }

    /// Applies container geometry to all managed windows, then redraws the overlays that depend on it (§9.7.5).
    public func applyLayout() {
        let layouts = LayoutApplier.apply(tree: model.tree, managed: managed, config: config)
        focus.updateBackdrop(config: config)
        splitHandles.update(layouts: layouts, root: model.tree.root, config: config)
    }

    /// Re-checks which window the OS has focused and adopts it if the layers disagree.
    public func checkAndUpdateFocus(fromClick: Bool = false) {
        if geometry.isSettling {
            geometry.deferFocusCheck(fromClick: fromClick)
            return
        }
        // Whatever was deferred is answered by this run, so clear it before the enabled guard. The
        // pre-split code cleared the flags at exactly this point, before returning early on a paused
        // engine.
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

    /// Moves the focused window between the tiling tree and the floating layer (§9.7.6).
    ///
    /// The directions do not share a tail: floating → tiling hands focus to the node the tree just
    /// installed; tiling → floating raises the float afterwards. Both then lay out and repaint.
    @discardableResult
    public func toggleFloating() -> WindowClass? {
        guard !geometry.isSettling else { return nil }
        guard let move = model.toggleFloating(focusedAt: focus.owner) else { return nil }

        switch move {
        case .becameTiled(let nodeID):
            focus.claimTilingFocus(nodeID: nodeID)
            applyLayout()
            focus.syncSystemFocus()
            return .tiled

        case .becameFloating(let windowID):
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
    public func orphanRescue() {
        safety.orphanRescue()
    }

    /// Graceful Restore: moves all parked offscreen windows back into visible bounds.
    public func gracefulRestore() {
        safety.gracefulRestore()
    }
}
