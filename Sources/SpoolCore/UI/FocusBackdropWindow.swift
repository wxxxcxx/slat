import SpoolKit
import AppKit

/// Focus Bubble Backdrop Window (气泡式半透明磨砂高亮底板)
///
/// Implements `.scratch/layout-core/spec.md` §4.2:
/// - Outer Rim: 1px / 0.5-1pt hairline border (clean distinct outline, NOT diffuse shadow/glow).
/// - Interior Mask: Bright frosted glass (NSVisualEffectView + subtle accent layer).
/// - Position & Z-Order: Sits strictly behind the focused window/container (`ignoresMouseEvents = true`).
/// - Concentric Corner Radius: `windowCornerRadius + backdropSpread` (parallel curvature with the enclosed window).
/// - Spreads into the gap by `backdropSpread` (`gap / 2`).
public final class FocusBackdropWindow: NSWindow {

    private let effectView: NSVisualEffectView
    private let rimOverlayView: NSView

    /// The rectangle this bubble was last placed at, or `nil` before the first placement.
    ///
    /// The layout pass now runs on every 0.3s tick, so an unchanged bubble must not re-run `setFrame` and
    /// reassign its corner radius on each of those ticks. See `OverlayPlacement`.
    private var placedRect: Rect?

    public init() {
        self.effectView = NSVisualEffectView()
        self.rimOverlayView = NSView()

        super.init(
            contentRect: .zero,
            styleMask: [.borderless],
            backing: .buffered,
            defer: false
        )

        self.isOpaque = false
        self.backgroundColor = .clear
        self.hasShadow = false
        self.ignoresMouseEvents = true
        self.level = NSWindow.Level(rawValue: NSWindow.Level.normal.rawValue - 1)
        self.collectionBehavior = [.canJoinAllSpaces, .transient, .ignoresCycle]

        setupViewHierarchy()
    }

    private func setupViewHierarchy() {
        effectView.blendingMode = .behindWindow
        effectView.material = .hudWindow
        effectView.state = .active
        effectView.wantsLayer = true

        rimOverlayView.wantsLayer = true
        if let layer = rimOverlayView.layer {
            layer.borderWidth = 1.0
            layer.borderColor = NSColor.white.withAlphaComponent(0.65).cgColor
            layer.backgroundColor = NSColor.controlAccentColor.withAlphaComponent(0.08).cgColor
        }

        effectView.addSubview(rimOverlayView)
        self.contentView = effectView
    }

    /// Updates the focus bubble geometry and positions it behind the specified target container.
    ///
    /// - Parameters:
    ///   - containerRect: Bounding rectangle of the focused container in screen top-left coordinates.
    ///   - config: Layout configuration containing `backdropSpread` and `windowCornerRadius`.
    ///   - targetWindowNumber: The WindowServer window number of the focused window to order behind.
    ///   - isProxy: Whether the target window is an in-process proxy snapshot window.
    public func update(
        containerRect: Rect,
        config: LayoutConfig,
        targetWindowNumber: Int? = nil,
        isProxy: Bool = false
    ) {
        let spread = config.backdropSpread
        let radius = config.windowCornerRadius + spread

        // Expand container rect by spread in all 4 directions
        let expandedRect = Rect(
            x: containerRect.x - spread,
            y: containerRect.y - spread,
            width: containerRect.width + (spread * 2.0),
            height: containerRect.height + (spread * 2.0)
        )

        // A bubble that is already visible at exactly this rectangle has nothing to redraw: the layout pass
        // runs on every 0.3s tick now, and repeating `setFrame` would repaint for no reason.
        guard OverlayPlacement.needsPlacing(current: placedRect, isVisible: isVisible, next: expandedRect) else {
            return
        }

        // Convert Screen Top-Left coordinates to AppKit Bottom-Left coordinates
        guard let primaryScreen = NSScreen.screens.first else { return }
        let primaryHeight = primaryScreen.frame.height
        let appKitOriginY = primaryHeight - (expandedRect.y + expandedRect.height)

        // Recorded only after the screen lookup proved the placement can happen: a bubble that could not be
        // placed yet must still be placed on the next tick.
        placedRect = expandedRect

        let appKitFrame = NSRect(
            x: expandedRect.x,
            y: appKitOriginY,
            width: expandedRect.width,
            height: expandedRect.height
        )

        self.setFrame(appKitFrame, display: true, animate: false)

        // Apply concentric corner radius and hairline border
        effectView.layer?.cornerRadius = radius
        effectView.layer?.masksToBounds = true

        rimOverlayView.frame = effectView.bounds
        rimOverlayView.layer?.cornerRadius = radius
        rimOverlayView.layer?.masksToBounds = true

        // Because self.level is strictly (normal - 1), all content windows (Layer 0)
        // and proxy windows (Layer 0) are natively layered ABOVE this backdrop window.
        if !self.isVisible {
            self.orderFront(nil)
        }
    }

    public func hide() {
        self.orderOut(nil)
    }
}
