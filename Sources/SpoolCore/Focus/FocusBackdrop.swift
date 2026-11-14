import SpoolOS
import AppKit
import SpoolSettings

/// The focus bubble: one window per Space, drawn behind that Space's focused tiling container, plus the rules
/// that decide whether the current Space's bubble is visible.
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
    private let desktop: DesktopReading
    private let makeWindow: () -> FocusBackdropWindow
    private var windows: [SpaceID: FocusBackdropWindow] = [:]

    init(
        trees: SpaceTrees,
        desktop: DesktopReading = SystemDesktop(),
        makeWindow: @escaping () -> FocusBackdropWindow = { FocusBackdropWindow() }
    ) {
        self.trees = trees
        self.desktop = desktop
        self.makeWindow = makeWindow
    }

    /// Draws the bubble around the focused tiling container, or hides it.
    func update(owner: FocusOwner, config: LayoutConfig, isEnabled: Bool) {
        let window = window(for: trees.currentSpaceID)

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

        // Rule 3: No bubble if the focused window is FullScreen or covers the full screen.
        // Geometry follows the focused Space, not whichever display this process calls active.
        let displays = desktop.displays()
        let geometry = ScreenGeometry.target(for: trees.currentSpaceID, in: displays)
        let screenBounds = geometry.visibleFrame
        if let windowID = focusedNode.windowID ?? focusedNode.allLeaves().first?.windowID,
           let focusedWindow = desktop.window(windowID) {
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
        window.update(containerRect: focusedRect, config: config, geometry: geometry)
    }

    /// Hides every Space's bubble without discarding it. Pausing and stopping the engine are session-wide
    /// transitions; an ordinary Space switch must not call this because each bubble follows its own Space.
    func hideAll() {
        for window in windows.values {
            window.hide()
        }
    }

    private func window(for spaceID: SpaceID) -> FocusBackdropWindow {
        if let window = windows[spaceID] {
            return window
        }

        let window = makeWindow()
        windows[spaceID] = window
        return window
    }

    /// Checks if the active space or the frontmost application is in native macOS fullscreen mode.
    ///
    /// Lives here rather than in the focus logic because both of its readers are bubble rules.
    var isCurrentSpaceFullScreen: Bool {
        // The focused window's own AX fullscreen flag is the whole answer: it is the window the bubble
        // would wrap, and it is already read through the desktop port. The previous raw-AX fallback
        // asked the frontmost application for its focused window, which is the same window in every
        // case the bubble cares about.
        desktop.focusedWindow()?.isFullScreen ?? false
    }
}
