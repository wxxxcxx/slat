import SpoolKit
import AppKit
import QuartzCore

/// Focus: which layer holds it, how a command moves it, and what the user sees once it moved.
///
/// Both focus paths end here. The command path (`focusLeft`, `focusTiling`, …) moves focus with the
/// tree or the floating layer. The observation path (`checkAndUpdateFocus`) reacts to what macOS
/// reports after an app switch or a click. They share one tail — record the winner, repaint the
/// bubble, tell the OS whose window is focused — because that tail is the part that has to stay
/// consistent between the two.
///
/// It owns the focus owner, the manual-focus cooldown and the backdrop window. That grouping is not
/// arbitrary: the bubble is a picture *of* the focus owner, and the cooldown exists to stop the OS
/// from contradicting it, so all three change together when focus policy changes. Nothing else here
/// is state — the trees and the managed set arrive as collaborators, and the enabled flag arrives as
/// an argument.
///
/// `ContainerTree.focusedNodeID` keeps tracking focus *inside the tiling tree* and is left untouched
/// when focus moves to a float, so returning with `focusTiling()` lands back where the user left off.
///
/// Spec: `docs/I3_FLOATING_WINDOWS.md` §9.3, §9.5, §9.6, §9.7.3.
@MainActor
final class FocusController {

    private let trees: SpaceTrees
    private let managed: ManagedWindows

    private let backdropWindow = FocusBackdropWindow()

    /// Who holds focus right now. The single source of truth for "which layer has focus".
    private(set) var owner: FocusOwner = .none

    /// When the user last moved focus by command.
    private var lastManualFocusTime: CFTimeInterval = 0

    /// The window that manual command targeted.
    private var manualFocusTargetWinID: WindowID?

    /// How long a manual focus command outranks the OS focus reading.
    private static let manualFocusCooldown: CFTimeInterval = 0.6

    init(trees: SpaceTrees, managed: ManagedWindows) {
        self.trees = trees
        self.managed = managed
    }

    // MARK: - Reading focus

    var isFloating: Bool { owner.isFloating }

    var floatingWindowID: WindowID? { owner.floatingWindowID }

    /// The window that currently holds focus, whichever layer it lives in.
    ///
    /// Callers that mean "the current focus" must use this rather than `tree.focusedWindowID`, which
    /// only ever answers for the tiling tree.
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

    /// Stores the focus owner verbatim.
    ///
    /// The pre-split property was a plain stored `FocusOwner`, so this setter must accept every case
    /// — including `.none` and `.floating` — rather than inferring one from the tree.
    func setOwner(_ newOwner: FocusOwner) {
        owner = newOwner
    }

    /// Records that a floating window holds focus, without touching the recency order.
    ///
    /// Used when the layer itself just changed the order (an insertion already marks the window most
    /// recent), so repeating that here would be a second, redundant write.
    func setFloatingOwner(_ windowID: WindowID) {
        owner = .floating(windowID)
    }

    /// Records that the tiling tree owns focus.
    ///
    /// `nodeID` is passed in rather than read from the tree so a caller can claim focus for a node it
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

    /// Directional focus across the current layer.
    ///
    /// The layers never cross: on a float, only left/right move (and wrap unconditionally); up/down are
    /// no-ops. On tiling focus the tree decides, untouched by the floating layer.
    ///
    /// Spec: `docs/I3_FLOATING_WINDOWS.md` §9.3.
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

    /// `focus parent` from a float leaves the layer and returns to the tiling tree.
    ///
    /// i3 jumps to the enclosing workspace because its floats are wrapped in a container; the flat
    /// layer has no wrapper, so the nearest equivalent is the tiling tree itself.
    ///
    /// Spec: `docs/I3_FLOATING_WINDOWS.md` §9.3.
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
            // A float has no children; descend into the tiling tree instead.
            focusTiling(config: config)
            return
        }
        trees.currentTree.focusChild()
        finishTilingMove(config: config)
    }

    /// Moves focus to the floating layer, targeting the most recently used float.
    ///
    /// Spec: `docs/I3_FLOATING_WINDOWS.md` §9.3.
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

    /// Moves focus back to the tiling tree, at the container that last held it.
    ///
    /// Spec: `docs/I3_FLOATING_WINDOWS.md` §9.3.
    func focusTiling(config: LayoutConfig) {
        claimTilingFocus(nodeID: trees.currentTree.focusedNodeID)
        recordManualFocus(targetWinID: focusedWindowID)
        updateBackdrop(config: config)
        syncSystemFocus()
    }

    // MARK: - Focus arriving from outside

    /// Runs a focus check after the click has settled.
    ///
    /// The OS focus change follows the mouse-up rather than preceding it, so an immediate check reads the
    /// *old* focused window. The delay is this type's business: it is part of observing focus, not part of
    /// installing event monitors.
    func checkAndUpdateFocusAfterClick(config: LayoutConfig) {
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.05) { [weak self] in
            self?.checkAndUpdateFocus(fromClick: true, config: config)
        }
    }

    /// Handles a focus change the OS reported.
    ///
    /// `fromClick` means the user pressed the mouse: the clicked container is resolved against the
    /// tree's rectangles, because the click lands on whichever window the application raised while the
    /// user meant the container they hit.
    ///
    /// Spec: `docs/I3_FLOATING_WINDOWS.md` §9.7.3.
    func checkAndUpdateFocus(fromClick: Bool, config: LayoutConfig) {
        // If the user recently navigated focus manually, do not let a stale AX focused window reading
        // override the user's manual focus unless the OS has caught up to the target.
        if !fromClick, mustIgnoreOSFocusReading() {
            updateBackdrop(config: config)
            return
        }

        guard let focused = SpoolKit.focusedWindow() else {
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

        let tree = trees.currentTree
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
    private func adoptClickedContainer(config: LayoutConfig) {
        let tree = trees.currentTree
        let mouseLoc = NSEvent.mouseLocation
        guard let primary = NSScreen.screens.first else { return }
        let clickPoint = Point(x: Double(mouseLoc.x), y: Double(primary.frame.height - mouseLoc.y))
        let layouts = tree.computeLayout(in: ScreenBounds.current)

        for (leafNode, winID) in tree.allLeaves() {
            if let rect = layouts[leafNode.id], rect.contains(clickPoint) {
                if tree.focusedNodeID != leafNode.id {
                    tree.focusedNodeID = leafNode.id
                    claimTilingFocus(nodeID: leafNode.id)
                    recordManualFocus(targetWinID: winID)
                    updateBackdrop(config: config)
                }
                return
            }
        }
    }

    /// Records a click on a tiled window's proxy.
    ///
    /// Returns `false` when the window is not in the current tree, so the caller can leave the click
    /// unhandled. The caller raises the proxy between this call and `presentAdopted`, because only
    /// `ManagedWindows` may order a proxy window and the raise belongs after focus is recorded but
    /// before the bubble is redrawn.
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

        if let currentOSFocused = SpoolKit.focusedWindow(),
           let target = manualFocusTargetWinID,
           currentOSFocused.id == target {
            lastManualFocusTime = 0
            return false
        }
        return true
    }

    /// Repairs focus after a float left the layer.
    ///
    /// `survivorsRemain` is passed in rather than looked up here, so this type does not have to know how the
    /// layer decides what is still in it — only that a survivor means "enter the layer" and none means
    /// "return to the tree".
    ///
    /// Spec: `docs/I3_FLOATING_WINDOWS.md` §9.7.3.
    func recoverFromLostFloat(survivorsRemain: Bool, config: LayoutConfig) {
        if survivorsRemain {
            focusFloating(config: config)
        } else {
            focusTiling(config: config)
        }
    }

    // MARK: - OS focus

    /// Focuses the real window that the layers say holds focus.
    func syncSystemFocus() {
        guard let winID = focusedWindowID else { return }
        // Focus real window even if parked offscreen as requested
        if let win = SpoolKit.findWindow(by: winID) {
            try? win.focus()
        }
    }

    /// Re-raises the floating windows so the stacking matches the layer order.
    ///
    /// `raiseSequence` is bottom-to-top. `AXRaise` puts its target directly below the frontmost
    /// application's window, so the *last* window raised ends up highest. To leave `order.last` on top,
    /// the list must be raised in its natural order: bottom first, top last.
    ///
    /// Spec: `docs/I3_FLOATING_WINDOWS.md` §9.5.
    func raiseFloatingWindows() {
        for id in managed.floatingLayer.raiseSequence {
            guard let window = SpoolKit.findWindow(by: id) else { continue }
            try? window.raise()
        }
    }

    // MARK: - The bubble

    /// Draws the bubble around the focused tiling container, or hides it.
    ///
    /// The rules are not cosmetic: they encode the three "no bubble here" cases (focus on a float, a
    /// native fullscreen Space, a window that fills the screen), which is why they live beside the
    /// window that draws it.
    ///
    /// Spec: `docs/DESIGN_SPEC.md` §4.2, `docs/I3_FLOATING_WINDOWS.md` §9.6.
    func updateBackdrop(config: LayoutConfig) {
        // The backdrop belongs to tiling containers only. Focus on a float has no container to wrap,
        // and `tree.focusedNode` does not become nil on its own — `focusedNodeID` still points at the
        // last tiled container — so this has to be an explicit branch rather than a guard that falls
        // out naturally.
        if owner.isFloating {
            backdropWindow.hide()
            return
        }

        let tree = trees.currentTree
        guard let focusedNode = tree.focusedNode else {
            backdropWindow.hide()
            return
        }

        // No window-count rule: a single tiled window still gets its bubble. The spread is `gap / 2`,
        // so with the default padding of 12 and gap of 12 the bubble sits at 6px inside the screen edge
        // and is never clipped.

        // Rule 2: No backdrop if the current Space is a macOS native FullScreen Space
        if isCurrentSpaceFullScreen {
            backdropWindow.hide()
            return
        }

        // Rule 3: No backdrop if the focused window is FullScreen or covers the full screen
        let screenBounds = ScreenBounds.current
        if let windowID = focusedNode.windowID ?? focusedNode.allLeaves().first?.windowID,
           let focusedWindow = SpoolKit.findWindow(by: windowID) {
            if focusedWindow.isFullScreen {
                backdropWindow.hide()
                return
            }
            if focusedNode.isLeaf,
               let frame = focusedWindow.frame,
               frame.width >= screenBounds.width - 10 &&
               frame.height >= screenBounds.height - 10 {
                backdropWindow.hide()
                return
            }
        }

        let layouts = tree.computeLayout(in: screenBounds)
        guard let focusedRect = layouts[focusedNode.id] else {
            backdropWindow.hide()
            return
        }

        // FocusBackdropWindow runs natively at Layer -1 (strictly below all Layer 0 content and proxy
        // windows).
        backdropWindow.update(containerRect: focusedRect, config: config)
    }

    func hideBackdrop() {
        backdropWindow.hide()
    }

    /// Checks if current active space or frontmost application is in native macOS fullscreen mode.
    var isCurrentSpaceFullScreen: Bool {
        // 1. Check focused window
        if let focused = SpoolKit.focusedWindow(), focused.isFullScreen {
            return true
        }
        // 2. Check frontmost application's main window
        if let frontApp = NSWorkspace.shared.frontmostApplication {
            let appElem = AXUIElementCreateApplication(frontApp.processIdentifier)
            var winVal: AnyObject?
            if AXUIElementCopyAttributeValue(appElem, kAXFocusedWindowAttribute as CFString, &winVal) == .success,
               let winElem = winVal,
               CFGetTypeID(winElem) == AXUIElementGetTypeID() {
                // The attribute is declared to return an AXUIElement and `CFGetTypeID` above already
                // proved it, so the downcast cannot fail at runtime.
                let element = unsafeDowncast(winElem, to: AXUIElement.self)
                if AccessibilityBridge.getBoolAttribute("AXFullScreen" as CFString, from: element) == true {
                    return true
                }
            }
        }
        return false
    }
}
