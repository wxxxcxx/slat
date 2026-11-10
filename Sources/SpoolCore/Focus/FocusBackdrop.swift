import SpoolKit
import AppKit

/// The focus bubble: one window drawn behind the focused tiling container, and the rules that decide
/// whether it is visible at all.
///
/// It owns the window and its visibility policy. The policy is not cosmetic — it encodes three "no bubble
/// here" cases (focus on a float, a native fullscreen Space, a window that fills the screen) — and each one
/// only concerns the bubble, which is why they are here and not in the focus logic that decides *who* has
/// focus.
///
/// One collaborator, the per-Space trees: the bubble wraps a *container*, and only the tree knows container
/// geometry. Who holds focus and whether the engine is running arrive as arguments, so this type never needs
/// to be told again when they change.
///
/// Spec: `.scratch/layout-core/spec.md` §4.2, `.scratch/floating-layer/spec.md` §6.
@MainActor
final class FocusBackdrop {

    private let trees: SpaceTrees
    private let window = FocusBackdropWindow()

    init(trees: SpaceTrees) {
        self.trees = trees
    }

    /// Draws the bubble around the focused tiling container, or hides it.
    func update(owner: FocusOwner, config: LayoutConfig, isEnabled: Bool) {
        // The bubble belongs to tiling containers only. Focus on a float has no container to wrap, and
        // `tree.focusedNode` does not become nil on its own — `focusedNodeID` still points at the last tiled
        // container — so this has to be an explicit branch rather than a guard that falls out naturally.
        if owner.isFloating {
            window.hide()
            return
        }

        guard isEnabled else {
            window.hide()
            return
        }

        let tree = trees.currentTree
        guard let focusedNode = tree.focusedNode else {
            window.hide()
            return
        }

        // No window-count rule: a single tiled window still gets its bubble. The spread is `gap / 2`, so with
        // the default padding of 12 and gap of 12 the bubble sits at 6px inside the screen edge and is never
        // clipped.

        // Rule 2: No bubble if the current Space is a macOS native FullScreen Space
        if isCurrentSpaceFullScreen {
            window.hide()
            return
        }

        // Rule 3: No bubble if the focused window is FullScreen or covers the full screen
        let screenBounds = ScreenBounds.current
        if let windowID = focusedNode.windowID ?? focusedNode.allLeaves().first?.windowID,
           let focusedWindow = SpoolKit.findWindow(by: windowID) {
            if focusedWindow.isFullScreen {
                window.hide()
                return
            }
            if focusedNode.isLeaf,
               let frame = focusedWindow.frame,
               frame.width >= screenBounds.width - 10 &&
               frame.height >= screenBounds.height - 10 {
                window.hide()
                return
            }
        }

        let layouts = tree.computeLayout(in: screenBounds)
        guard let focusedRect = layouts[focusedNode.id] else {
            window.hide()
            return
        }

        // FocusBackdropWindow runs natively at Layer -1 (strictly below all Layer 0 content and proxy windows).
        window.update(containerRect: focusedRect, config: config)
    }

    func hide() {
        window.hide()
    }

    /// Checks if the active space or the frontmost application is in native macOS fullscreen mode.
    ///
    /// Lives here rather than in the focus logic because both of its readers are bubble rules.
    var isCurrentSpaceFullScreen: Bool {
        // 1. Check the focused window
        if let focused = SpoolKit.focusedWindow(), focused.isFullScreen {
            return true
        }
        // 2. Check the frontmost application's main window
        if let frontApp = NSWorkspace.shared.frontmostApplication {
            let appElem = AXUIElementCreateApplication(frontApp.processIdentifier)
            var winVal: AnyObject?
            if AXUIElementCopyAttributeValue(appElem, kAXFocusedWindowAttribute as CFString, &winVal) == .success,
               let winElem = winVal,
               CFGetTypeID(winElem) == AXUIElementGetTypeID() {
                // The attribute is declared to return an AXUIElement and `CFGetTypeID` above already proved
                // it, so the downcast cannot fail at runtime.
                let element = unsafeDowncast(winElem, to: AXUIElement.self)
                if AccessibilityBridge.getBoolAttribute("AXFullScreen" as CFString, from: element) == true {
                    return true
                }
            }
        }
        return false
    }
}
