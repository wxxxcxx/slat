import SpoolOS
import AppKit
import QuartzCore
import SpoolSettings

/// Which layer holds focus, and how a command moves it.
///
/// Both focus paths end here. The command path (`focusLeft`, `focusTiling`, …) moves focus with the tree or
/// the floating layer; the observation path (`checkAndUpdateFocus`) reacts to what macOS reports after an app
/// switch or a click. They share one tail — record the winner, repaint the bubble, tell the OS whose window is
/// focused — because that tail has to stay consistent between the two.
///
/// It owns the focus owner and the manual-focus cooldown, which exist for the same reason: the cooldown stops
/// a stale OS reading from contradicting the owner. The bubble is `FocusBackdrop`, a drawing rule rather than
/// a focus rule, and this type only asks it to repaint.
///
/// `ContainerTree.focusedNodeID` keeps tracking focus *inside the Container Tree* and is left untouched when
/// focus moves to a float, so returning with `focusTiling()` lands back where the user left off.
///
/// Spec: `.scratch/floating-layer/spec.md` §3, §9.5, §9.6, §9.7.3.
@MainActor
final class FocusController {

    private let trees: SpaceTrees
    private let managed: ManagedWindows
    private let desktop: DesktopReading
    private let writer: WindowWriting

    /// 焦点与层级写入被拒时的报告口：焦点没跳过去、浮层没升到顶，都是用户能看见而代码原先不记的事。
    private let diagnostics: DiagnosticsReporting

    private let backdrop: FocusBackdrop

    /// Who holds focus right now. The single source of truth for "which layer has focus".
    private(set) var owner: FocusOwner = .none

    /// When the user last moved focus by command.
    private var lastManualFocusTime: CFTimeInterval = 0

    /// The window that manual command targeted.
    private var manualFocusTargetWinID: WindowID?

    /// How long a manual focus command outranks the OS focus reading.
    private static let manualFocusCooldown: CFTimeInterval = 0.6

    /// Whether the engine is driving windows.
    ///
    /// A copy of the coordinator's flag, written only by `setEnabled`. It lives here because every repaint
    /// needs it and the nine focus paths that repaint must not each take another argument for it. There is
    /// exactly one writer, so the copy cannot drift.
    private(set) var isEnabled = true

    init(
        trees: SpaceTrees,
        managed: ManagedWindows,
        desktop: DesktopReading = SystemDesktop(),
        writer: WindowWriting = SystemWindowWriter(),
        diagnostics: DiagnosticsReporting = NoopDiagnostics()
    ) {
        self.trees = trees
        self.managed = managed
        self.desktop = desktop
        self.writer = writer
        self.diagnostics = diagnostics
        self.backdrop = FocusBackdrop(trees: trees, desktop: desktop)
    }

    // MARK: - Reading focus

    var isFloating: Bool { owner.isFloating }

    var floatingWindowID: WindowID? { owner.floatingWindowID }

    /// The window that holds focus, whichever layer it lives in. Use this rather than `tree.focusedWindowID`,
    /// which only answers for the Container Tree.
    var focusedWindowID: WindowID? {
        switch owner {
        case .tiling:
            return trees.currentTree.focusedWindowID
        case .floating(let id):
            return id
        case .none:
            return trees.currentTree.focusedWindowID
        }
    }

    // MARK: - Writing focus

    /// Mirrors the coordinator's enabled flag. Single writer.
    func setEnabled(_ enabled: Bool) {
        isEnabled = enabled
    }

    /// Stores the focus owner verbatim: the coordinator's `focusOwner` was a plain stored property, so this
    /// setter must accept every case — including `.none` and `.floating` — rather than inferring one.
    func setOwner(_ newOwner: FocusOwner) {
        owner = newOwner
    }

    /// Records that a floating window holds focus, without touching the recency order: an insertion already
    /// marked it most recent, so repeating that here would be a redundant write.
    func setFloatingOwner(_ windowID: WindowID) {
        owner = .floating(windowID)
    }

    /// Records that the Container Tree owns focus. `nodeID` is passed in so a caller can claim focus for a node it
    /// has just installed, which is what the layer toggle does.
    func claimTilingFocus(nodeID: UUID?) {
        owner = nodeID.map(FocusOwner.tiling) ?? .none
    }

    /// Records the user's manual focus move so the OS reading cannot undo it.
    private func recordManualFocus(targetWinID: WindowID?) {
        lastManualFocusTime = CACurrentMediaTime()
        manualFocusTargetWinID = targetWinID
    }

    // MARK: - Commands

    func focusLeft(config: LayoutConfig) { directional(.left, config: config) }
    func focusRight(config: LayoutConfig) { directional(.right, config: config) }
    func focusUp(config: LayoutConfig) { directional(.up, config: config) }
    func focusDown(config: LayoutConfig) { directional(.down, config: config) }

    /// Directional focus across the current layer (§9.3).
    ///
    /// The layers never cross: on a float only left/right move, wrapping unconditionally, and up/down are
    /// no-ops; on tiling focus the tree decides, untouched by the floating layer.
    private func directional(_ direction: Direction, config: LayoutConfig) {
        if case .floating(let currentID) = owner {
            guard let next = managed.floatingLayer.neighbour(of: currentID, direction: direction) else {
                return   // up/down on a float: i3 returns NULL, so nothing happens.
            }
            moveToFloat(next, config: config)
            return
        }

        trees.currentTree.focusDirection(direction)
        finishTilingMove(config: config)
    }

    func focusNext(config: LayoutConfig) {
        if case .floating = owner {
            directional(.right, config: config)
            return
        }
        trees.currentTree.focusNext()
        finishTilingMove(config: config)
    }

    func focusPrev(config: LayoutConfig) {
        if case .floating = owner {
            directional(.left, config: config)
            return
        }
        trees.currentTree.focusPrev()
        finishTilingMove(config: config)
    }

    /// `focus parent` from a float leaves the layer and returns to the Container Tree (§9.3).
    ///
    /// i3 jumps to the enclosing workspace because its floats are wrapped in a container; the flat layer has
    /// no wrapper, so the nearest equivalent is the Container Tree itself.
    func focusParent(config: LayoutConfig) {
        if case .floating = owner {
            focusTiling(config: config)
            return
        }
        trees.currentTree.focusParent()
        // `focus parent` moves focus to a split container, not to a window, so there is no window to
        // hand OS focus to. That asymmetry is inherited unchanged: the pre-split `focusParent` never
        // called `focusSystemWindow` either.
        finishTilingMove(config: config, syncSystemFocus: false)
    }

    func focusChild(config: LayoutConfig) {
        if case .floating = owner {
            // A float has no children; descend into the Container Tree instead.
            focusTiling(config: config)
            return
        }
        trees.currentTree.focusChild()
        finishTilingMove(config: config)
    }

    /// Moves focus to the floating layer, targeting the most recently used float.
    ///
    /// Spec: `.scratch/floating-layer/spec.md` §3.
    func focusFloating(config: LayoutConfig) {
        guard let entry = managed.floatingLayer.entryPoint,
              managed.floatingLayer.order.contains(entry) else {
            if owner.isFloating {
                focusTiling(config: config)
            }
            return
        }
        moveToFloat(entry, config: config)
    }

    /// Moves focus back to the Container Tree, at the container that last held it.
    ///
    /// Spec: `.scratch/floating-layer/spec.md` §3.
    func focusTiling(config: LayoutConfig) {
        claimTilingFocus(nodeID: trees.currentTree.focusedNodeID)
        recordManualFocus(targetWinID: focusedWindowID)
        updateBackdrop(config: config)
        syncSystemFocus()
    }

    // MARK: - Focus arriving from outside

    /// Runs a focus check after the click has settled: the OS focus change follows the mouse-up, so an
    /// immediate check would read the *old* focused window.
    func checkAndUpdateFocusAfterClick(config: LayoutConfig) {
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.05) { [weak self] in
            self?.checkAndUpdateFocus(fromClick: true, config: config)
        }
    }

    /// Handles a focus change the OS reported (§9.7.3).
    ///
    /// `fromClick` means the user pressed the mouse: the clicked container is resolved against the tree's
    /// rectangles, because the click lands on whichever window the application raised while the user meant the
    /// container they hit.
    func checkAndUpdateFocus(fromClick: Bool, config: LayoutConfig) {
        // If the user recently navigated focus manually, do not let a stale AX focused window reading
        // override the user's manual focus unless the OS has caught up to the target.
        if !fromClick, mustIgnoreOSFocusReading() {
            updateBackdrop(config: config)
            return
        }

        guard let focused = desktop.focusedWindow() else {
            updateBackdrop(config: config)
            return
        }

        // A float is never in the tree, so it has to be recognised BEFORE the tree lookup below: that
        // lookup fails for every floating window and its early return would make this branch
        // unreachable.
        if managed.floatingLayer.contains(focused.id) {
            if owner != .floating(focused.id) {
                setFloatingOwner(focused.id)
                managed.floatingLayer.touchRecency(focused.id)
                updateBackdrop(config: config)
                raiseFloatingWindows()
            }
            return
        }

        // A keyboard focus can land on any display, and each display may be showing its own Space.
        // Search every Known Space before giving up: the current tree is only the previous focus Space,
        // not necessarily the Space that owns the newly focused window.
        guard let located = trees.knownSpaces().first(where: {
            $0.tree.findLeaf(by: focused.id) != nil
        }) else {
            updateBackdrop(config: config)
            return
        }
        if trees.currentSpaceID != located.spaceID {
            trees.switchTo(spaceID: located.spaceID, config: config)
        }
        let tree = located.tree
        guard let leaf = tree.findLeaf(by: focused.id) else {
            updateBackdrop(config: config)
            return
        }

        if fromClick {
            adoptClickedContainer(config: config)
            return
        }

        // Rule: if the focused container is a split container (e.g. selected via focusParent) and the
        // OS focused window is one of its children, PRESERVE the parent focus. The OS focused window
        // is simply the active leaf within this parent.
        if let currentFocusedNode = tree.focusedNode, currentFocusedNode.isSplit {
            if currentFocusedNode.contains(windowID: focused.id) {
                updateBackdrop(config: config)
                return
            }
        }

        // External focus change (e.g. the user switched apps via Cmd+Tab to a window outside the
        // current container).
        if tree.focusedNodeID != leaf.id {
            tree.focusedNodeID = leaf.id
            claimTilingFocus(nodeID: leaf.id)
            updateBackdrop(config: config)
        }
    }

    /// Adopts the tiled container under the cursor, if the user clicked one.
    ///
    /// The click point and the layout rectangles come from the same target display, and the pointer
    /// position is already in engine coordinates (the desktop port flips it). No AppKit screen list is
    /// consulted here.
    private func adoptClickedContainer(config: LayoutConfig) {
        let tree = trees.currentTree
        let displays = desktop.displays()
        let geometry = ScreenGeometry.target(for: trees.currentSpaceID, in: displays)
        let layouts = tree.computeLayout(in: geometry.visibleFrame)
        let leafLayouts = Dictionary(
            uniqueKeysWithValues: tree.allLeaves().compactMap { leaf in
                layouts[leaf.node.id].map { (leaf.node.id, $0) }
            }
        )

        guard let nodeID = ClickHitTest.hit(
            point: desktop.pointerLocation(),
            on: geometry.display,
            layouts: leafLayouts
        ),
        let leaf = tree.allLeaves().first(where: { $0.node.id == nodeID }) else {
            return
        }

        if tree.focusedNodeID != leaf.node.id {
            tree.focusedNodeID = leaf.node.id
            claimTilingFocus(nodeID: leaf.node.id)
            recordManualFocus(targetWinID: leaf.windowID)
            updateBackdrop(config: config)
        }
    }

    /// Records a click on a tiled window's proxy. Returns `false` when the window is not in the current tree.
    ///
    /// The caller raises the proxy between this and `presentAdopted`: only `ManagedWindows` may order a proxy,
    /// and the raise belongs after focus is recorded but before the bubble is redrawn.
    @discardableResult
    func adoptProxyClick(_ windowID: WindowID) -> Bool {
        let tree = trees.currentTree
        guard let leaf = tree.findLeaf(by: windowID) else { return false }
        tree.focusedNodeID = leaf.id
        claimTilingFocus(nodeID: leaf.id)
        recordManualFocus(targetWinID: windowID)
        return true
    }

    /// Repaints the bubble and hands OS focus to the window `adoptProxyClick` adopted.
    func presentAdopted(_ windowID: WindowID, config: LayoutConfig) {
        updateBackdrop(config: config)
        syncSystemFocus()
    }

    // MARK: - Shared tails

    private func moveToFloat(_ windowID: WindowID, config: LayoutConfig) {
        setFloatingOwner(windowID)
        managed.floatingLayer.touchRecency(windowID)
        recordManualFocus(targetWinID: windowID)
        updateBackdrop(config: config)
        syncSystemFocus()
        raiseFloatingWindows()
    }

    private func finishTilingMove(config: LayoutConfig, syncSystemFocus: Bool = true) {
        claimTilingFocus(nodeID: trees.currentTree.focusedNodeID)
        recordManualFocus(targetWinID: focusedWindowID)
        updateBackdrop(config: config)
        if syncSystemFocus {
            self.syncSystemFocus()
        }
    }

    // MARK: - Cooldown

    /// Whether an incoming OS focus reading must be ignored because the user just moved focus by
    /// command and the OS has not caught up.
    ///
    /// Clears the cooldown once the OS agrees with the manual target: from that point on the user's
    /// next action, not this bookkeeping, decides where focus goes.
    private func mustIgnoreOSFocusReading() -> Bool {
        let timeSinceManual = CACurrentMediaTime() - lastManualFocusTime
        guard timeSinceManual < Self.manualFocusCooldown else { return false }

        if let currentOSFocused = desktop.focusedWindow(),
           let target = manualFocusTargetWinID,
           currentOSFocused.id == target {
            lastManualFocusTime = 0
            return false
        }
        return true
    }

    /// Repairs focus when the focused float is no longer in the layer (§9.7.3).
    ///
    /// A float leaves the layer by being closed, minimised, made fullscreen or hidden, so focus can be sitting
    /// on a window that is not managed. Fall back to a surviving float, or to the Container Tree when none is left.
    func recoverFocusIfFloatLost(config: LayoutConfig) {
        guard let lost = owner.floatingWindowID,
              !managed.floatingLayer.order.contains(lost) else {
            return
        }
        if managed.floatingLayer.isEmpty {
            focusTiling(config: config)
        } else {
            focusFloating(config: config)
        }
    }

    // MARK: - OS focus

    /// Focuses the real window that the layers say holds focus.
    func syncSystemFocus() {
        guard let winID = focusedWindowID else { return }
        // Focus real window even if parked offscreen as requested. A refusal here is not fatal: the
        // layer still says this window holds focus, and the next focus check will try again. 但拒绝要留
        // 证据：焦点没跳过去是用户看得见的事，而代码里原先一个字都不留。
        do {
            try writer.activate(winID)
        } catch let refusal {
            diagnostics.writeRefused(winID, error: refusal, title: title(of: winID))
        }
    }

    /// 失败时才读的标题。
    ///
    /// 聚焦与升层都在热路径上，成功时一次可访问性往返也不该多花；只有在要报告拒绝时才问系统。
    private func title(of windowID: WindowID) -> String? {
        desktop.window(windowID)?.title
    }

    /// Re-raises the floating windows so the stacking matches the layer order (§9.5).
    ///
    /// `raiseSequence` is bottom-to-top and `AXRaise` puts its target directly below the frontmost window, so
    /// the last one raised ends up highest: raise in that order and `order.last` stays on top.
    func raiseFloatingWindows() {
        for id in managed.floatingLayer.raiseSequence {
            do {
                try writer.raise(id)
            } catch let refusal {
                diagnostics.writeRefused(id, error: refusal, title: title(of: id))
            }
        }
    }

    // MARK: - The bubble

    /// Repaints the bubble for the current focus owner.
    func updateBackdrop(config: LayoutConfig) {
        backdrop.update(owner: owner, config: config, isEnabled: isEnabled)
    }

    func hideAllBackdrops() {
        backdrop.hideAll()
    }

    var isCurrentSpaceFullScreen: Bool { backdrop.isCurrentSpaceFullScreen }
}
