import SpoolKit
import AppKit

/// Main runtime coordinator for the Spool window manager application.
///
/// Implements DESIGN_SPEC.md architecture:
/// - Manages ContainerTree and recalculates geometries on screen/window changes.
/// - Drives Four-State window evaluation (Normal, Centered, Blur Snapshot Proxy, Icon-Only Proxy).
/// - Manages UI Overlays (Focus Bubble Backdrop, Split Handles, Proxy Windows, Drag-to-Swap).
/// - Enforces Crash Safety (Orphan Rescue on startup, Graceful Restore on quit).
@MainActor
public final class TilingCoordinator {

    private var treesBySpace: [UInt64: ContainerTree] = [:]
    private var currentSpaceID: UInt64 = 1

    /// The floating layer for the active Space.
    ///
    /// Kept beside the tiling tree rather than inside it: floating windows have no
    /// parent, no children and no ratios, so they cannot join `ContainerNode`
    /// without breaking `computeLayout`'s promise to lay out every node.
    ///
    /// Spec: `docs/I3_FLOATING_WINDOWS.md` §9.1, §9.7.3.
    public private(set) var floatingLayer = FloatingLayer()

    /// The single source of truth for which layer holds focus.
    ///
    /// `ContainerTree.focusedNodeID` keeps tracking focus *inside the tiling tree*
    /// and is left untouched when focus moves to a float, so returning with
    /// `focusTiling()` lands back where the user left off.
    ///
    /// Spec: `docs/I3_FLOATING_WINDOWS.md` §9.7.3.
    public internal(set) var focusOwner: FocusOwner = .none

    /// Cached classification for every window the coordinator manages.
    ///
    /// Stage two of `WindowClassifier` costs a cross-process Accessibility round
    /// trip, so its answer is kept here and reused: `syncWindows` runs every 0.3s
    /// and must not re-probe. An entry is dropped only when the window leaves.
    ///
    /// Spec: `docs/I3_FLOATING_WINDOWS.md` §9.2 细则 2.
    internal var classCache: [WindowID: WindowClass] = [:]
    internal var sizeSettableCache: [WindowID: Bool] = [:]
    internal var subroleCache: [WindowID: String?] = [:]

    public var tree: ContainerTree {
        get {
            if let existing = treesBySpace[currentSpaceID] {
                return existing
            }
            let newTree = ContainerTree(config: config)
            treesBySpace[currentSpaceID] = newTree
            return newTree
        }
        set {
            treesBySpace[currentSpaceID] = newValue
        }
    }
    public var config: LayoutConfig
    public private(set) var isEnabled: Bool = true

    // UI Overlays
    private let backdropWindow: FocusBackdropWindow
    private let dragToSwapOverlay: DragToSwapOverlay
    private var proxyWindows: [WindowID: OverflowProxyWindow] = [:]
    private var splitHandles: [UUID: SplitHandleOverlay] = [:]

    // Background Snapshot Worker
    private let snapshotWorker: OffscreenSnapshotWorker

    // Window Observation Timer
    private var syncTimer: Timer?
    private var activeDraggedProxy: WindowID?

    /// Set while a floating geometry command is polling for its read-back.
    ///
    /// The poll pumps the run loop, which means the sync timer can fire mid-command.
    /// `syncWindows` must not run then: it could classify, insert or remove windows
    /// before the command has read its verdict.
    public internal(set) var isApplyingFloatingGeometry = false
    internal var pendingFocusCheck = false
    internal var pendingFocusCheckFromClick = false

    // Focus Tracking Observers & Monitors
    private var appActivationObserver: Any?
    private var mouseClickMonitor: Any?
    private var localClickMonitor: Any?
    private var spaceChangeObserver: Any?

    // Manual Focus Cooldown (prevents async OS focus latency from reverting tree focus)
    private var lastManualFocusTime: CFTimeInterval = 0
    private var manualFocusTargetWinID: WindowID? = nil

    private func recordManualFocus(targetWinID: WindowID?) {
        lastManualFocusTime = CACurrentMediaTime()
        manualFocusTargetWinID = targetWinID
    }

    public init(config: LayoutConfig = .default) {
        self.config = config
        self.currentSpaceID = SkyLightBridge.activeSpaceID
        let initialTree = ContainerTree(config: config)
        self.treesBySpace[currentSpaceID] = initialTree
        self.backdropWindow = FocusBackdropWindow()
        self.dragToSwapOverlay = DragToSwapOverlay()
        self.snapshotWorker = OffscreenSnapshotWorker(refreshIntervalMs: config.snapshotRefreshIntervalMs)

        setupSnapshotWorker()
    }

    private func setupSnapshotWorker() {
        snapshotWorker.onSnapshotReady = { [weak self] windowID, screenshot in
            Task { @MainActor [weak self] in
                self?.proxyWindows[windowID]?.updateSnapshot(screenshot)
            }
        }
    }

    // MARK: - Lifecycle (Start, Stop, Safety)

    /// Starts the tiling coordinator: rescues orphan windows, constructs initial tree, and begins event loop.
    public func start() {
        guard isEnabled else { return }

        // 1. Orphan Rescue (DESIGN_SPEC.md §5.5): Pull back any windows left offscreen from previous runs
        orphanRescue()

        // 2. Initial Active Z-Order Spiral / Dwindle Layout (DESIGN_SPEC.md §5.3)
        retileAll()

        // 3. Start Background Snapshot Worker
        snapshotWorker.start()

        // 4. Start periodic sync for window state detection
        syncTimer = Timer.scheduledTimer(withTimeInterval: 0.3, repeats: true) { [weak self] _ in
            Task { @MainActor [weak self] in
                self?.syncWindows()
            }
        }

        // 5. Setup immediate focus observation (app switch and window click)
        setupFocusObservation()
    }

    /// Stops the tiling coordinator gracefully, restoring all windows to visible screen bounds.
    public func stop() {
        syncTimer?.invalidate()
        syncTimer = nil

        if let obs = appActivationObserver {
            NSWorkspace.shared.notificationCenter.removeObserver(obs)
            appActivationObserver = nil
        }
        if let monitor = mouseClickMonitor {
            NSEvent.removeMonitor(monitor)
            mouseClickMonitor = nil
        }
        if let monitor = localClickMonitor {
            NSEvent.removeMonitor(monitor)
            localClickMonitor = nil
        }
        if let obs = spaceChangeObserver {
            NSWorkspace.shared.notificationCenter.removeObserver(obs)
            spaceChangeObserver = nil
        }

        snapshotWorker.stop()

        // Graceful Restore (DESIGN_SPEC.md §5.5)
        gracefulRestore()

        // Hide all UI overlays
        backdropWindow.hide()
        dragToSwapOverlay.hide()

        for proxy in proxyWindows.values {
            proxy.orderOut(nil)
        }
        proxyWindows.removeAll()

        for handle in splitHandles.values {
            handle.orderOut(nil)
        }
        splitHandles.removeAll()
    }

    public func toggleEnabled() {
        isEnabled.toggle()
        if isEnabled {
            retileAll()
        } else {
            gracefulRestore()
            backdropWindow.hide()
            for proxy in proxyWindows.values { proxy.orderOut(nil) }
            for handle in splitHandles.values { handle.orderOut(nil) }
        }
    }

    // MARK: - Screen Bounds Helper

    /// Retrieves the usable desktop area (in Screen Top-Left coordinates) excluding Dock and Menu Bar.
    public var currentScreenBounds: Rect {
        guard let screen = NSScreen.main ?? NSScreen.screens.first else {
            return Rect(x: 0, y: 0, width: 1920, height: 1080)
        }

        let frame = screen.frame
        let visibleFrame = screen.visibleFrame

        // Convert AppKit visibleFrame to Top-Left screen coordinates
        let topY = frame.height - (visibleFrame.origin.y + visibleFrame.height)

        return Rect(
            x: visibleFrame.origin.x,
            y: topY,
            width: visibleFrame.width,
            height: visibleFrame.height
        )
    }

    // MARK: - Window Management & Tiling

    /// Re-scans visible windows and builds the active Z-order spiral tree from scratch.
    public func retileAll() {
        guard isEnabled else { return }

        let windows = SpoolKit.visibleWindows().filter { isManagedWindow($0) }
        let windowIDs = windows.map { $0.id }

        let screenBounds = currentScreenBounds
        tree.insertDwindle(windowIDs: windowIDs, in: screenBounds)

        applyLayout()
    }

    /// Handles switching between macOS Spaces, preserving layouts independently per space.
    public func handleSpaceChanged() {
        guard isEnabled else { return }

        let newSpaceID = SkyLightBridge.activeSpaceID
        guard newSpaceID != currentSpaceID else { return }

        // Hide focus backdrop on space transition
        backdropWindow.hide()

        currentSpaceID = newSpaceID

        // If tree for this space does not have windows yet, initialize it with dwindle layout
        if tree.allWindowIDs.isEmpty {
            let visible = SpoolKit.visibleWindows().filter { isManagedWindow($0) }
            if !visible.isEmpty {
                for w in visible {
                    for (sID, otherTree) in treesBySpace where sID != currentSpaceID {
                        otherTree.remove(windowID: w.id)
                    }
                }
                tree.insertDwindle(windowIDs: visible.map { $0.id }, in: currentScreenBounds)
            }
        }

        applyLayout()
        syncWindows()
    }

    /// Periodic sync checking for newly opened or closed windows.
    private func syncWindows() {
        guard isEnabled, activeDraggedProxy == nil, !isApplyingFloatingGeometry else { return }

        // 1. Detect if active Space changed
        let spaceID = SkyLightBridge.activeSpaceID
        if spaceID != currentSpaceID {
            handleSpaceChanged()
            return
        }

        // 2. Query on-screen windows on the active space.
        //
        // This uses the wider enumeration on purpose: `visibleWindows()` drops every
        // non-standard window, so dialogs and panels never reached the coordinator.
        // The floating layer needs to see them for navigation to have a target.
        //
        // Spec: docs/I3_FLOATING_WINDOWS.md §9.7.2.
        let currentWindows = SpoolKit.onScreenWindows().filter { isManagedWindow($0) }
        let currentIDs = Set(currentWindows.map { $0.id })

        // Both layers count as "already known". Using the tiling tree alone would
        // make every floating window look new on every tick, and the loop below
        // would re-insert it into the tiling tree 0.3s later, forever.
        //
        // Spec: docs/I3_FLOATING_WINDOWS.md §9.7.1.
        let managedIDs = Set(tree.allWindowIDs).union(floatingLayer.order)

        // 3. Query all open windows across the entire operating system
        let allOpenIDs = Set(SpoolKit.windows(filter: .all).map { $0.id })

        // Split on classification: tiling windows join the tree, floating windows
        // join the layer, ignored ones are left alone.
        let newIDs = currentIDs.subtracting(managedIDs)
        for window in currentWindows where newIDs.contains(window.id) {
            let id = window.id

            // If this window was previously tracked in another Space's tree,
            // migrate it out of that Space because it is now on the active Space!
            for (sID, otherTree) in treesBySpace where sID != currentSpaceID {
                if otherTree.contains(windowID: id) {
                    otherTree.remove(windowID: id)
                    snapshotWorker.unregister(windowID: id)
                    proxyWindows[id]?.orderOut(nil)
                    proxyWindows.removeValue(forKey: id)
                }
            }

            switch classify(window) {
            case .tiled:
                tree.insert(windowID: id, in: currentScreenBounds)
            case .floating:
                floatingLayer.add(id)
            case .ignored:
                break
            }
        }

        // Detect closed or departed (moved to other Space) windows from current Space.
        // The removal path must clear both layers: a window can be tiled, floating,
        // or neither, and leaving it in one while dropping it from the other is the
        // failure mode §9.7.1 warns about.
        var removedAny = false
        let unconfirmedIDs = managedIDs.subtracting(currentIDs)
        for id in unconfirmedIDs {
            if !allOpenIDs.contains(id) {
                // Window is completely closed / terminated in the OS
                tree.remove(windowID: id)
                forget(id)
                snapshotWorker.unregister(windowID: id)
                proxyWindows[id]?.orderOut(nil)
                proxyWindows.removeValue(forKey: id)
                removedAny = true
            } else {
                // Window is still open in OS: check whether it moved away to another Space or entered native fullscreen
                let spaces = SkyLightBridge.spacesForWindow(windowID: id)
                let isWindowFullScreen = SpoolKit.findWindow(by: id)?.isFullScreen ?? false

                if isWindowFullScreen || (!spaces.isEmpty && !spaces.contains(currentSpaceID)) {
                    // Window has gone fullscreen or moved away from this Space! Remove from current Space tree
                    tree.remove(windowID: id)
                    forget(id)
                    snapshotWorker.unregister(windowID: id)
                    proxyWindows[id]?.orderOut(nil)
                    proxyWindows.removeValue(forKey: id)
                    removedAny = true

                    // Preemptively add to target Space tree if that tree is already initialized AND window is not fullscreen
                    if !isWindowFullScreen,
                       let targetSpace = spaces.first,
                       let targetTree = treesBySpace[targetSpace],
                       !targetTree.contains(windowID: id) {
                        targetTree.insert(windowID: id, in: currentScreenBounds)
                    }
                }
            }
        }

        // Also clean up any other space trees for closed windows
        for (sID, otherTree) in treesBySpace where sID != currentSpaceID {
            let otherClosed = Set(otherTree.allWindowIDs).subtracting(allOpenIDs)
            for id in otherClosed {
                otherTree.remove(windowID: id)
                snapshotWorker.unregister(windowID: id)
                proxyWindows[id]?.orderOut(nil)
                proxyWindows.removeValue(forKey: id)
            }
        }

        // Prune the floating layer against what is still manageable, not merely
        // still open. A float that the user minimised, made fullscreen, or whose
        // application hid stays in `allOpenIDs` forever, so pruning on that set
        // alone would leave it in the navigation order and the raise sequence with
        // no way to reach it.
        //
        // Spec: docs/I3_FLOATING_WINDOWS.md §9.7.6.
        let stillManageable = Set(currentWindows.map { $0.id })
        floatingLayer.prune(toLive: stillManageable)
        classCache = classCache.filter { allOpenIDs.contains($0.key) }
        sizeSettableCache = sizeSettableCache.filter { allOpenIDs.contains($0.key) }
        subroleCache = subroleCache.filter { allOpenIDs.contains($0.key) }

        // If the focused float just became unmanageable or no longer exists in the layer,
        // fall back to surviving float if available, otherwise hand focus back to the tiling tree.
        if let lost = focusOwner.floatingWindowID, !floatingLayer.order.contains(lost) {
            if !floatingLayer.isEmpty {
                focusFloating()
            } else {
                focusTiling()
            }
        }

        if !newIDs.isEmpty || removedAny {
            applyLayout()
        } else {
            checkAndUpdateFocus()
        }
    }

    // MARK: - Focus Observation & Click Tracking

    private func setupFocusObservation() {
        appActivationObserver = NSWorkspace.shared.notificationCenter.addObserver(
            forName: NSWorkspace.didActivateApplicationNotification,
            object: nil,
            queue: .main
        ) { [weak self] _ in
            Task { @MainActor [weak self] in
                self?.checkAndUpdateFocus()
            }
        }

        spaceChangeObserver = NSWorkspace.shared.notificationCenter.addObserver(
            forName: NSWorkspace.activeSpaceDidChangeNotification,
            object: nil,
            queue: .main
        ) { [weak self] _ in
            Task { @MainActor [weak self] in
                self?.handleSpaceChanged()
            }
        }

        mouseClickMonitor = NSEvent.addGlobalMonitorForEvents(matching: [.leftMouseDown]) { [weak self] _ in
            self?.scheduleFocusCheckAfterClick()
        }

        localClickMonitor = NSEvent.addLocalMonitorForEvents(matching: [.leftMouseDown]) { [weak self] event in
            self?.scheduleFocusCheckAfterClick()
            return event
        }
    }

    private func scheduleFocusCheckAfterClick() {
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.05) { [weak self] in
            self?.checkAndUpdateFocus(fromClick: true)
        }
    }

    /// Checks the currently focused system window and updates container tree focus if changed.
    public func checkAndUpdateFocus(fromClick: Bool = false) {
        if isApplyingFloatingGeometry {
            pendingFocusCheck = true
            if fromClick {
                pendingFocusCheckFromClick = true
            }
            return
        }
        pendingFocusCheck = false
        pendingFocusCheckFromClick = false

        guard isEnabled else { return }

        // If user recently navigated focus manually (within last 0.6 seconds),
        // do not let a stale AX focused window reading override the user's manual focus
        // unless the OS has caught up to the target window.
        let timeSinceManual = CACurrentMediaTime() - lastManualFocusTime
        if timeSinceManual < 0.6 && !fromClick {
            if let currentOSFocused = SpoolKit.focusedWindow(),
               let target = manualFocusTargetWinID,
               currentOSFocused.id == target {
                lastManualFocusTime = 0
            } else {
                updateFocusBackdrop()
                return
            }
        }

        guard let focused = SpoolKit.focusedWindow() else {
            updateFocusBackdrop()
            return
        }

        // A float is never in the tree, so it has to be recognised BEFORE the
        // tree lookup below: that lookup fails for every floating window and its
        // early return would make this branch unreachable.
        //
        // Spec: docs/I3_FLOATING_WINDOWS.md §9.7.3.
        if floatingLayer.contains(focused.id) {
            if focusOwner != .floating(focused.id) {
                focusOwner = .floating(focused.id)
                floatingLayer.touchRecency(focused.id)
                updateFocusBackdrop()
                raiseFloatingWindows()
            }
            return
        }

        guard let leaf = tree.findLeaf(by: focused.id) else {
            updateFocusBackdrop()
            return
        }

        // If fromClick is true, user explicitly clicked with mouse
        if fromClick {
            let mouseLoc = NSEvent.mouseLocation
            guard let primary = NSScreen.screens.first else { return }
            let clickPoint = Point(x: Double(mouseLoc.x), y: Double(primary.frame.height - mouseLoc.y))
            let layouts = tree.computeLayout(in: currentScreenBounds)

            for (leafNode, winID) in tree.allLeaves() {
                if let rect = layouts[leafNode.id], rect.contains(clickPoint) {
                    if tree.focusedNodeID != leafNode.id {
                        tree.focusedNodeID = leafNode.id
                        claimTilingFocus()
                        recordManualFocus(targetWinID: winID)
                        updateFocusBackdrop()
                    }
                    return
                }
            }
            return
        }

        // Rule: If currently focused container is a split container (e.g. selected via focusParent),
        // and the OS focused window is one of the child windows inside this container,
        // PRESERVE the parent container focus! The OS focused window is simply the active leaf within this parent.
        if let currentFocusedNode = tree.focusedNode, currentFocusedNode.isSplit {
            if currentFocusedNode.contains(windowID: focused.id) {
                updateFocusBackdrop()
                return
            }
        }

        // External focus change (e.g. user switched apps via Cmd+Tab to a window outside the current container)
        if tree.focusedNodeID != leaf.id {
            tree.focusedNodeID = leaf.id
            claimTilingFocus()
            updateFocusBackdrop()
        }
    }

    /// Computes and applies container geometry to all managed windows and overlay components.
    ///
    /// Floating windows are deliberately absent here: they are not in `ContainerTree`,
    /// so `allLeaves()` never yields one, and their geometry stays whatever the user
    /// and the application put it at. This is why the layer is kept beside the tree
    /// rather than inside it — a layout pass cannot flatten a float by accident.
    ///
    /// Spec: `docs/I3_FLOATING_WINDOWS.md` §9.7.5.
    public func applyLayout() {
        guard isEnabled else { return }

        let screenBounds = currentScreenBounds
        let layouts = tree.computeLayout(in: screenBounds)
        let leaves = tree.allLeaves()

        for (leafNode, winID) in leaves {
            guard let containerRect = layouts[leafNode.id] else { continue }
            guard let window = SpoolKit.findWindow(by: winID) else { continue }

            // Evaluate Four-State Window Rendering Mechanism
            let state = TilingEvaluator.evaluate(
                limits: window.limits,
                containerRect: containerRect,
                screenBounds: screenBounds,
                config: config
            )

            applyState(state, to: window, containerRect: containerRect)
        }

        updateFocusBackdrop()
        updateSplitHandles(layouts: layouts)
    }

    private func applyState(
        _ state: WindowTileState,
        to window: Window,
        containerRect: Rect
    ) {
        switch state {
        case .normal(let frame), .centered(let frame, _):
            // Destroy / hide proxy window
            if let proxy = proxyWindows[window.id] {
                proxy.orderOut(nil)
                proxyWindows.removeValue(forKey: window.id)
            }
            snapshotWorker.unregister(windowID: window.id)

            // Position real window on screen
            try? window.setFrame(frame, clampToLimits: false)

        case .blurSnapshotProxy(_, let offscreenRect, let ratio, let captureSize):
            // 1. 先盖后移 (Cover First, Then Move): 先在原容器位置显示并置顶代理窗口，遮挡真实窗口
            let proxy = getOrCreateProxyWindow(for: window)
            proxy.update(state: state, config: config)
            proxy.orderFront(nil)

            // 2. 在代理窗口遮挡下，将真实窗口移至离屏位置 (保留 1px 锚点)
            try? window.setFrame(offscreenRect, clampToLimits: false)

            // 3. 注册后台截图轮询更新
            snapshotWorker.registerOrUpdate(
                windowID: window.id,
                targetAspectRatio: ratio,
                bestCaptureSize: captureSize
            )

        case .iconOnlyProxy(_, let offscreenRect):
            // 1. 先盖后移: 先在原容器位置显示图标代理窗口
            let proxy = getOrCreateProxyWindow(for: window)
            proxy.update(state: state, config: config)
            proxy.orderFront(nil)

            // 2. 将真实窗口移至离屏位置
            try? window.setFrame(offscreenRect, clampToLimits: false)

            // 3. 从截图队列解绑
            snapshotWorker.unregister(windowID: window.id)
        }
    }

    private func getOrCreateProxyWindow(for window: Window) -> OverflowProxyWindow {
        if let existing = proxyWindows[window.id] {
            return existing
        }

        let proxy = OverflowProxyWindow(windowID: window.id, pid: window.pid)

        proxy.onClicked = { [weak self] in
            Task { @MainActor [weak self] in
                guard let self = self else { return }
                if let leaf = self.tree.findLeaf(by: window.id) {
                    self.tree.focusedNodeID = leaf.id
                    self.claimTilingFocus()
                    self.recordManualFocus(targetWinID: window.id)
                    proxy.orderFront(nil)
                    self.updateFocusBackdrop()
                    self.focusSystemWindow()
                }
            }
        }

        proxy.onDragChanged = { [weak self] cursorPoint in
            Task { @MainActor [weak self] in
                self?.handleProxyDragChanged(sourceWinID: window.id, cursor: cursorPoint)
            }
        }

        proxy.onDragEnded = { [weak self] cursorPoint in
            Task { @MainActor [weak self] in
                self?.handleProxyDragEnded(sourceWinID: window.id, cursor: cursorPoint)
            }
        }

        proxyWindows[window.id] = proxy
        return proxy
    }

    // MARK: - Focus Bubble Backdrop (DESIGN_SPEC.md §4.2)

    public func updateFocusBackdrop() {
        // The backdrop belongs to tiling containers only. Focus on a float has no
        // container to wrap, and `tree.focusedNode` does not become nil on its own
        // — `focusedNodeID` still points at the last tiled container — so this has
        // to be an explicit branch rather than a guard that falls out naturally.
        //
        // Spec: docs/I3_FLOATING_WINDOWS.md §9.6.
        if focusOwner.isFloating {
            backdropWindow.hide()
            return
        }

        guard isEnabled, let focusedNode = tree.focusedNode else {
            backdropWindow.hide()
            return
        }

        // No window-count rule: a single tiled window still gets its bubble. The
        // spread is `gap / 2`, so with the default padding of 12 and gap of 12 the
        // bubble sits at 6px inside the screen edge and is never clipped.
        //
        // Spec: docs/I3_FLOATING_WINDOWS.md §9.6.

        // Rule 2: No backdrop if current Space is a macOS native FullScreen Space
        if isCurrentSpaceFullScreen {
            backdropWindow.hide()
            return
        }

        // Rule 3: No backdrop if the focused window is FullScreen or covers full screen
        if let wID = focusedNode.windowID ?? focusedNode.allLeaves().first?.windowID,
           let win = SpoolKit.findWindow(by: wID) {
            if win.isFullScreen {
                backdropWindow.hide()
                return
            }
            if focusedNode.isLeaf,
               let frame = win.frame,
               frame.width >= currentScreenBounds.width - 10 &&
               frame.height >= currentScreenBounds.height - 10 {
                backdropWindow.hide()
                return
            }
        }

        let layouts = tree.computeLayout(in: currentScreenBounds)
        guard let focusedRect = layouts[focusedNode.id] else {
            backdropWindow.hide()
            return
        }

        // FocusBackdropWindow runs natively at Layer -1 (strictly below all Layer 0 content & proxy windows)
        backdropWindow.update(
            containerRect: focusedRect,
            config: config
        )
    }

    /// Checks if current active space or frontmost application is in native macOS fullscreen mode.
    public var isCurrentSpaceFullScreen: Bool {
        // 1. Check focused window
        if let focused = SpoolKit.focusedWindow(), focused.isFullScreen {
            return true
        }
        // 2. Check frontmost application's main window
        if let frontApp = NSWorkspace.shared.frontmostApplication {
            let appElem = AXUIElementCreateApplication(frontApp.processIdentifier)
            var winVal: AnyObject?
            if AXUIElementCopyAttributeValue(appElem, kAXFocusedWindowAttribute as CFString, &winVal) == .success,
               let winElem = winVal {
                if AccessibilityBridge.getBoolAttribute("AXFullScreen" as CFString, from: winElem as! AXUIElement) == true {
                    return true
                }
            }
        }
        return false
    }

    // MARK: - Gap Hover Split Handles (DESIGN_SPEC.md §4.3)

    private func updateSplitHandles(layouts: [UUID: Rect]) {
        guard let root = tree.root else { return }

        var activeSplitIDs = Set<UUID>()

        func inspectNode(_ node: ContainerNode) {
            switch node {
            case .leaf:
                break
            case .split(let sID, let orientation, let children, _):
                guard children.count > 1, let parentRect = layouts[sID] else { return }
                activeSplitIDs.insert(sID)

                for i in 0..<(children.count - 1) {
                    let leftChild = children[i]
                    let rightChild = children[i + 1]

                    guard let leftRect = layouts[leftChild.id],
                          layouts[rightChild.id] != nil else { continue }

                    let gapRect: Rect
                    if orientation == .horizontal {
                        gapRect = Rect(
                            x: leftRect.maxX,
                            y: leftRect.y,
                            width: config.gap,
                            height: leftRect.height
                        )
                    } else {
                        gapRect = Rect(
                            x: leftRect.x,
                            y: leftRect.maxY,
                            width: leftRect.width,
                            height: config.gap
                        )
                    }

                    let handle = splitHandles[sID] ?? SplitHandleOverlay(
                        splitNodeID: sID,
                        leftChildIndex: i,
                        orientation: orientation
                    )

                    handle.onRatioDelta = { [weak self] splitID, index, delta in
                        Task { @MainActor [weak self] in
                            guard let self else { return }
                            self.tree.adjustRatio(
                                splitNodeID: splitID,
                                leftIndex: index,
                                delta: delta,
                                minSize: self.config.minContainerSize,
                                parentRect: parentRect
                            )
                            self.applyLayout()
                        }
                    }

                    handle.update(gapRect: gapRect)
                    splitHandles[sID] = handle
                }

                for child in children {
                    inspectNode(child)
                }
            }
        }

        inspectNode(root)

        // Clean up unused handles
        for (sID, handle) in splitHandles where !activeSplitIDs.contains(sID) {
            handle.orderOut(nil)
            splitHandles.removeValue(forKey: sID)
        }
    }

    // MARK: - Drag to Swap (DESIGN_SPEC.md §4.4)

    private func handleProxyDragChanged(sourceWinID: WindowID, cursor: Point) {
        activeDraggedProxy = sourceWinID
        let layouts = tree.computeLayout(in: currentScreenBounds)

        // Find container under cursor
        for (leaf, winID) in tree.allLeaves() where winID != sourceWinID {
            guard let rect = layouts[leaf.id] else { continue }
            if rect.contains(cursor) {
                dragToSwapOverlay.highlight(containerRect: rect)
                return
            }
        }
        dragToSwapOverlay.hide()
    }

    private func handleProxyDragEnded(sourceWinID: WindowID, cursor: Point) {
        dragToSwapOverlay.hide()
        activeDraggedProxy = nil

        let layouts = tree.computeLayout(in: currentScreenBounds)
        for (leaf, targetWinID) in tree.allLeaves() where targetWinID != sourceWinID {
            guard let rect = layouts[leaf.id] else { continue }
            if rect.contains(cursor) {
                // Swap windows in container tree
                tree.swapWindows(sourceWinID, targetWinID)
                applyLayout()
                return
            }
        }
    }

    // MARK: - Focus Ownership

    /// The window that currently holds focus, whichever layer it lives in.
    ///
    /// Callers that mean "the current focus" must use this rather than
    /// `tree.focusedWindowID`, which only ever answers for the tiling tree.
    public var focusedWindowID: WindowID? {
        switch focusOwner {
        case .tiling:
            return tree.focusedWindowID
        case .floating(let id):
            return id
        case .none:
            return tree.focusedWindowID
        }
    }

    /// The tiling container that holds focus, ignoring the floating layer.
    ///
    /// This is what draws the backdrop and what `applyLayout` reasons about; the
    /// floating layer has no container to point at.
    public var focusedTiledNode: ContainerNode? {
        tree.focusedNode
    }

    /// Whether focus currently rests on a floating window.
    public var isFocusFloating: Bool {
        focusOwner.isFloating
    }

    /// Records that the tiling tree owns focus, keeping the two layers consistent.
    private func claimTilingFocus() {
        if let id = tree.focusedNodeID {
            focusOwner = .tiling(id)
        } else {
            focusOwner = .none
        }
    }

    // MARK: - Focus Navigation Commands

    public func focusLeft() { focusDirectional(.left) }
    public func focusRight() { focusDirectional(.right) }
    public func focusUp() { focusDirectional(.up) }
    public func focusDown() { focusDirectional(.down) }

    /// Directional focus across the current layer.
    ///
    /// The layers never cross: on a float, only left/right move (and wrap
    /// unconditionally); up/down are no-ops. On tiling focus the tree decides,
    /// untouched by the floating layer.
    ///
    /// Spec: `docs/I3_FLOATING_WINDOWS.md` §9.3.
    private func focusDirectional(_ direction: Direction) {
        guard !isApplyingFloatingGeometry else { return }
        if case .floating(let currentID) = focusOwner {
            guard let next = floatingLayer.neighbour(of: currentID, direction: direction) else {
                return   // up/down on a float: i3 returns NULL, so nothing happens.
            }
            focusOwner = .floating(next)
            floatingLayer.touchRecency(next)
            recordManualFocus(targetWinID: next)
            updateFocusBackdrop()
            focusSystemWindow()
            raiseFloatingWindows()
            return
        }

        tree.focusDirection(direction)
        claimTilingFocus()
        recordManualFocus(targetWinID: focusedWindowID)
        updateFocusBackdrop()
        focusSystemWindow()
    }

    public func focusNext() {
        guard !isApplyingFloatingGeometry else { return }
        if case .floating = focusOwner {
            focusDirectional(.right)
            return
        }
        tree.focusNext()
        claimTilingFocus()
        recordManualFocus(targetWinID: focusedWindowID)
        updateFocusBackdrop()
        focusSystemWindow()
    }

    public func focusPrev() {
        guard !isApplyingFloatingGeometry else { return }
        if case .floating = focusOwner {
            focusDirectional(.left)
            return
        }
        tree.focusPrev()
        claimTilingFocus()
        recordManualFocus(targetWinID: focusedWindowID)
        updateFocusBackdrop()
        focusSystemWindow()
    }

    /// `focus parent` from a float leaves the layer and returns to the tiling tree.
    ///
    /// i3 jumps to the enclosing workspace because its floats are wrapped in a
    /// container; the flat layer has no wrapper, so the nearest equivalent is the
    /// tiling tree itself.
    ///
    /// Spec: `docs/I3_FLOATING_WINDOWS.md` §9.3.
    public func focusParent() {
        guard !isApplyingFloatingGeometry else { return }
        if case .floating = focusOwner {
            focusTiling()
            return
        }
        tree.focusParent()
        claimTilingFocus()
        recordManualFocus(targetWinID: focusedWindowID)
        updateFocusBackdrop()
    }

    public func focusChild() {
        guard !isApplyingFloatingGeometry else { return }
        if case .floating = focusOwner {
            // A float has no children; descend into the tiling tree instead.
            focusTiling()
            return
        }
        tree.focusChild()
        claimTilingFocus()
        recordManualFocus(targetWinID: focusedWindowID)
        updateFocusBackdrop()
        focusSystemWindow()
    }

    /// Moves focus to the floating layer, targeting the most recently used float.
    ///
    /// Spec: `docs/I3_FLOATING_WINDOWS.md` §9.3.
    public func focusFloating() {
        guard !isApplyingFloatingGeometry else { return }
        guard let entry = floatingLayer.entryPoint, floatingLayer.order.contains(entry) else {
            if focusOwner.isFloating {
                focusTiling()
            }
            return
        }
        focusOwner = .floating(entry)
        floatingLayer.touchRecency(entry)
        recordManualFocus(targetWinID: entry)
        updateFocusBackdrop()
        focusSystemWindow()
        raiseFloatingWindows()
    }

    /// Moves focus back to the tiling tree, at the container that last held it.
    ///
    /// Spec: `docs/I3_FLOATING_WINDOWS.md` §9.3.
    public func focusTiling() {
        guard !isApplyingFloatingGeometry else { return }
        claimTilingFocus()
        recordManualFocus(targetWinID: focusedWindowID)
        updateFocusBackdrop()
        focusSystemWindow()
    }

    private func focusSystemWindow() {
        guard let winID = focusedWindowID else { return }
        // Focus real window even if parked offscreen as requested
        if let win = SpoolKit.findWindow(by: winID) {
            try? win.focus()
        }
    }

    // MARK: - Toggling Between Layers

    /// Moves the focused window between the tiling tree and the floating layer.
    ///
    /// This is the operation that makes the layer worth having: without it a window
    /// is either always tiled or always floating, decided once at classification
    /// time.
    ///
    /// Spec: `docs/I3_FLOATING_WINDOWS.md` §9.7.6.
    @discardableResult
    public func toggleFloating() -> WindowClass? {
        guard !isApplyingFloatingGeometry else { return nil }
        // Floating -> tiling.
        if let windowID = focusOwner.floatingWindowID {
            floatingLayer.remove(windowID)
            tree.insert(windowID: windowID, in: currentScreenBounds)
            classCache[windowID] = .tiled
            if let win = SpoolKit.findWindow(by: windowID) {
                subroleCache[windowID] = win.subrole
            }
            claimTilingFocus()
            applyLayout()
            updateFocusBackdrop()
            focusSystemWindow()
            return .tiled
        }

        // Tiling -> floating.
        guard let windowID = tree.focusedWindowID else { return nil }
        tree.remove(windowID: windowID)
        // A tiled window that becomes a float must be able to accept geometry
        // writes, otherwise its size is not ours to keep; record the real answer
        // rather than assuming.
        let liveWindow = SpoolKit.findWindow(by: windowID)
        let sizeIsSettable = liveWindow?.isResizable ?? false
        floatingLayer.add(windowID)
        floatingLayer.cache(windowID, as: .floating, sizeIsSettable: sizeIsSettable)
        classCache[windowID] = .floating
        sizeSettableCache[windowID] = sizeIsSettable
        if let liveWindow {
            subroleCache[windowID] = liveWindow.subrole
        }
        focusOwner = .floating(windowID)

        applyLayout()
        updateFocusBackdrop()
        focusSystemWindow()
        raiseFloatingWindows()
        return .floating
    }

    // MARK: - Floating Geometry Commands

    /// Moves the focused float by one step. Silent when nothing can move.
    ///
    /// Three stages, per §9.4: ask whether the window accepts a position write;
    /// write; then read back over a settle window to learn what actually happened.
    /// The return code alone cannot answer that — macOS reports success for a
    /// write it ignores — so the outcome is judged from the readings.
    @discardableResult
    public func moveFloating(_ direction: Direction) -> GeometryOutcome? {
        guard !isApplyingFloatingGeometry else { return nil }
        guard let id = focusOwner.floatingWindowID else { return nil }
        guard let window = SpoolKit.findWindow(by: id) else { return nil }
        // Probing AXPosition, not AXSize: a window can accept one and refuse the
        // other, and asking the wrong question would block a move that works.
        guard window.isMovable else { return .refused }
        guard let before = window.frame else { return nil }

        let target = FloatingGeometry.moveTarget(from: before, direction: direction)
        try? window.move(to: target.origin)

        guard let observed = settledFrame(of: window, differingFrom: before) else {
            return GeometryOutcome.refused
        }
        return FloatingGeometry.outcome(before: before, requested: target, observed: observed)
    }

    /// Resizes the focused float by one step. Silent when nothing can resize.
    @discardableResult
    public func resizeFloating(_ direction: Direction) -> GeometryOutcome? {
        guard !isApplyingFloatingGeometry else { return nil }
        guard let id = focusOwner.floatingWindowID else { return nil }
        guard let window = SpoolKit.findWindow(by: id) else { return nil }
        guard window.isResizable else { return .refused }
        guard let before = window.frame else { return nil }

        let target = FloatingGeometry.resizeTarget(from: before, direction: direction)
        let newSize = Size(width: max(1, target.size.width), height: max(1, target.size.height))
        try? window.resize(to: newSize)

        // Resizing to the left / up moves the origin as well as changing the size:
        // the opposite edge has to stay put, and a size write alone leaves the
        // window anchored at its old origin.
        let originMoved = abs(target.origin.x - before.origin.x) >= 1
            || abs(target.origin.y - before.origin.y) >= 1
        if originMoved {
            try? window.move(to: target.origin)
        }

        guard let observed = settledFrame(of: window, differingFrom: before) else {
            return GeometryOutcome.refused
        }
        return FloatingGeometry.outcome(before: before, requested: target, observed: observed)
    }

    /// Polls the window's geometry until it differs from `before`, or gives up.
    ///
    /// The write lands 50–55ms later on this machine, so a single immediate read
    /// reports the old geometry and would make every write look refused. Returns
    /// `nil` when nothing changed within the settle window, which the caller turns
    /// into `.refused`.
    private func settledFrame(of window: Window, differingFrom before: Rect) -> Rect? {
        let deadline = Date().addingTimeInterval(FloatingGeometry.settleTimeout)
        var observed: Rect?

        // This runs on the main actor, so it must not sleep: `Thread.sleep` here
        // would freeze the menu bar and stall the 0.3s sync timer for up to the
        // whole settle window. Pumping the run loop keeps the app responsive while
        // still returning the verdict synchronously, which the IPC reply needs.
        isApplyingFloatingGeometry = true
        defer {
            isApplyingFloatingGeometry = false
            if pendingFocusCheck {
                let fromClick = pendingFocusCheckFromClick
                pendingFocusCheck = false
                pendingFocusCheckFromClick = false
                checkAndUpdateFocus(fromClick: fromClick)
            }
        }

        while Date() < deadline {
            RunLoop.current.run(
                mode: .default,
                before: Date().addingTimeInterval(FloatingGeometry.settlePollInterval)
            )
            guard let current = window.frame else { continue }
            if !FloatingGeometry.rectsEqual(current, before) {
                observed = current
                break
            }
        }
        return observed
    }

    /// Re-raises the floating windows so the stacking matches the layer order.
    ///
    /// `raiseSequence` is bottom-to-top. `AXRaise` puts its target directly below
    /// the frontmost application's window, so the *last* window raised ends up
    /// highest. To leave `order.last` on top, the list must be raised in its
    /// natural order: bottom first, top last.
    ///
    /// Spec: `docs/I3_FLOATING_WINDOWS.md` §9.5.
    private func raiseFloatingWindows() {
        for id in floatingLayer.raiseSequence {
            guard let window = SpoolKit.findWindow(by: id) else { continue }
            try? window.raise()
        }
    }

    // MARK: - Safety Mechanisms (DESIGN_SPEC.md §5.5)

    /// Orphan Rescue: On startup, restores windows located offscreen from previous abnormal shutdowns.
    public func orphanRescue() {
        let screenBounds = currentScreenBounds
        let allWindows = SpoolKit.visibleWindows()

        for win in allWindows {
            guard let frame = win.frame else { continue }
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
                try? win.setFrame(rescueRect, clampToLimits: true)
            }
        }
    }

    /// Graceful Restore: Moves all parked offscreen windows back into visible screen bounds on shutdown.
    public func gracefulRestore() {
        let screenBounds = currentScreenBounds
        for (winID, _) in proxyWindows {
            if let win = SpoolKit.findWindow(by: winID) {
                let restoreRect = Rect(
                    x: screenBounds.midX - 350,
                    y: screenBounds.midY - 250,
                    width: 700,
                    height: 500
                )
                try? win.setFrame(restoreRect, clampToLimits: true)
            }
        }
    }

    // MARK: - Managed Window Filter Whitelist (DESIGN_SPEC.md §5.6)

    /// Classifies a window into tiled / floating / ignored, reusing cached answers.
    ///
    /// Stage one is free, so it runs every time. Stage two costs one Accessibility
    /// round trip per window and therefore runs once: its answer is cached and only
    /// dropped when the window is forgotten or its subrole changes. This is the rule
    /// that keeps a 0.3s sync tick from turning into one AX probe per window per tick.
    ///
    /// Spec: `docs/I3_FLOATING_WINDOWS.md` §9.2, §9.7.6.
    internal func classify(
        id: WindowID,
        facts: WindowFacts,
        querySizeSettable: () -> Bool
    ) -> WindowClass {
        // Detect runtime subrole change: invalidate cache only when both old and new are non-nil and differ
        // (or when transitioning from an initial nil/uninitialized state to a concrete non-nil subrole).
        // A transient nil reading (AX hiccup) on an already-classified window is NOT treated as a subrole change.
        if let newSubrole = facts.subrole {
            if let previousSubrole = subroleCache[id] {
                if let prev = previousSubrole {
                    if prev != newSubrole {
                        classCache.removeValue(forKey: id)
                        sizeSettableCache.removeValue(forKey: id)
                        floatingLayer.invalidate(id)
                        subroleCache[id] = newSubrole
                    }
                } else {
                    // Transitioned from initial nil to concrete subrole
                    classCache.removeValue(forKey: id)
                    sizeSettableCache.removeValue(forKey: id)
                    floatingLayer.invalidate(id)
                    subroleCache[id] = newSubrole
                }
            } else {
                subroleCache[id] = newSubrole
            }
        } else {
            // facts.subrole is nil: record .some(nil) only if window was not previously recorded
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

    internal func classify(_ window: Window) -> WindowClass {
        classify(id: window.id, facts: WindowFacts(window), querySizeSettable: { window.isResizable })
    }

    /// Whether the window is managed at all (tiled or floating).
    private func isManagedWindow(_ window: Window) -> Bool {
        guard classify(window) != .ignored else { return false }
        if window.isMinimized || window.isFullScreen { return false }
        if let app = NSRunningApplication(processIdentifier: window.pid.rawValue), app.isHidden {
            return false
        }
        return true
    }

    /// Forgets every cached classification for a window that is gone.
    internal func forget(_ windowID: WindowID) {
        classCache.removeValue(forKey: windowID)
        sizeSettableCache.removeValue(forKey: windowID)
        subroleCache.removeValue(forKey: windowID)
        floatingLayer.remove(windowID)
        if let focused = focusOwner.floatingWindowID, !floatingLayer.order.contains(focused) {
            if !floatingLayer.isEmpty {
                focusFloating()
            } else {
                focusTiling()
            }
        }
    }
}
