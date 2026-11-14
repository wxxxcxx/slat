import SpoolOS
import AppKit
import SpoolSettings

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
        // 每个 Space 有自己的气泡窗口；`.transient` 提供单 Space 亲和性并让窗口随所属 Space 隐藏/显示。
        // 不能用 `.canJoinAllSpaces`：那会让旧 Space 的气泡在新 Space 先闪一下，再被布局隐藏。
        self.collectionBehavior = [.transient, .ignoresCycle]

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

    /// Updating uses the display geometry the engine passed in; the window itself never reads a screen list.
    ///
    /// - Parameters:
    ///   - containerRect: Bounding rectangle of the focused container in screen top-left coordinates.
    ///   - config: Layout configuration containing `backdropSpread` and `windowCornerRadius`.
    ///   - geometry: Target display and the AppKit flip constant for this pass.
    ///   - targetWindowNumber: The WindowServer window number of the focused window to order behind.
    ///   - isProxy: Whether the target window is an in-process proxy snapshot window.
    func update(
        containerRect: Rect,
        config: LayoutConfig,
        geometry: ScreenGeometry,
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

        // Convert Screen Top-Left coordinates to AppKit Bottom-Left coordinates. The flip constant
        // belongs to the primary screen, so a bubble on a secondary display lands correctly too.
        let appKitFrame = geometry.appKitRect(for: expandedRect)

        // Recorded only after the geometry proved the placement can happen: a bubble that could not be
        // placed yet must still be placed on the next tick.
        placedRect = expandedRect

        self.setFrame(appKitFrame.cgRect, display: true, animate: false)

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
