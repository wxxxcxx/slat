import SpoolKit
import AppKit

/// Hover Split Handle Window (Gap 悬浮分割把手)
///
/// Implements `.scratch/layout-core/spec.md` §4.3:
/// - Sits within the narrow rectangle of the `Gap` between adjacent sibling containers.
/// - Default: Transparent.
/// - Mouse Hover: Fades in a centered pill-shaped indicator bar and changes the cursor to double-arrow resize.
/// - Mouse Drag: Real-time updates of adjacent container ratios respecting `minContainerSize`.
public final class SplitHandleOverlay: NSWindow {

    public let splitNodeID: UUID
    public let leftChildIndex: Int
    public let orientation: SplitOrientation

    private let handleContainerView: NSView
    private let pillBarView: NSView
    private var trackingArea: NSTrackingArea?

    /// Callbacks invoked during mouse drag interaction
    public var onRatioDelta: ((UUID, Int, Double) -> Void)?

    private var initialMousePoint: NSPoint?

    /// The gap rectangle this handle was last placed at, or `nil` before the first placement.
    ///
    /// The layout pass runs on every 0.3s tick, so a handle whose gap did not change must not re-run
    /// `setFrame` or rebuild its tracking area on each of those ticks. See `OverlayPlacement`.
    private var placedGapRect: Rect?

    public init(
        splitNodeID: UUID,
        leftChildIndex: Int,
        orientation: SplitOrientation
    ) {
        self.splitNodeID = splitNodeID
        self.leftChildIndex = leftChildIndex
        self.orientation = orientation

        self.handleContainerView = NSView()
        self.pillBarView = NSView()

        super.init(
            contentRect: .zero,
            styleMask: [.borderless],
            backing: .buffered,
            defer: false
        )

        self.isOpaque = false
        self.backgroundColor = .clear
        self.hasShadow = false
        self.level = .floating
        self.collectionBehavior = [.canJoinAllSpaces, .transient]
        self.acceptsMouseMovedEvents = true

        setupViewHierarchy()
    }

    private func setupViewHierarchy() {
        handleContainerView.wantsLayer = true
        pillBarView.wantsLayer = true

        if let pillLayer = pillBarView.layer {
            pillLayer.backgroundColor = NSColor.labelColor.withAlphaComponent(0.45).cgColor
            pillLayer.cornerRadius = 2.0
            pillLayer.masksToBounds = true
        }

        pillBarView.alphaValue = 0.0
        handleContainerView.addSubview(pillBarView)
        self.contentView = handleContainerView
    }

    /// Positions the split handle overlay within the gap rectangle between containers.
    ///
    /// A handle that is already visible at exactly this gap is left alone: the layout pass now runs on every
    /// 0.3s tick, and re-placing an unchanged handle would rebuild its tracking area three times a second.
    public func update(gapRect: Rect) {
        guard OverlayPlacement.needsPlacing(current: placedGapRect, isVisible: isVisible, next: gapRect) else {
            return
        }
        guard let primaryScreen = NSScreen.screens.first else { return }
        let primaryHeight = primaryScreen.frame.height
        let appKitOriginY = primaryHeight - (gapRect.y + gapRect.height)

        // Recorded only after the screen lookup proved the placement can happen: a handle that could not be
        // placed yet must still be placed on the next tick.
        placedGapRect = gapRect

        let appKitFrame = NSRect(
            x: gapRect.x,
            y: appKitOriginY,
            width: gapRect.width,
            height: gapRect.height
        )

        self.setFrame(appKitFrame, display: true, animate: false)

        let bounds = handleContainerView.bounds
        if orientation == .horizontal {
            // Vertical pill bar in horizontal gap
            let pillW: CGFloat = 4.0
            let pillH: CGFloat = min(48.0, bounds.height * 0.4)
            pillBarView.frame = NSRect(
                x: (bounds.width - pillW) / 2.0,
                y: (bounds.height - pillH) / 2.0,
                width: pillW,
                height: pillH
            )
        } else {
            // Horizontal pill bar in vertical gap
            let pillW: CGFloat = min(48.0, bounds.width * 0.4)
            let pillH: CGFloat = 4.0
            pillBarView.frame = NSRect(
                x: (bounds.width - pillW) / 2.0,
                y: (bounds.height - pillH) / 2.0,
                width: pillW,
                height: pillH
            )
        }

        // Recreate tracking area
        if let oldTracking = trackingArea {
            handleContainerView.removeTrackingArea(oldTracking)
        }
        let tracking = NSTrackingArea(
            rect: bounds,
            options: [.mouseEnteredAndExited, .mouseMoved, .activeAlways, .cursorUpdate],
            owner: self,
            userInfo: nil
        )
        handleContainerView.addTrackingArea(tracking)
        self.trackingArea = tracking

        if !self.isVisible {
            self.orderFront(nil)
        }
    }

    // MARK: - Hover Events & Cursor Management

    public override func mouseEntered(with event: NSEvent) {
        NSAnimationContext.runAnimationGroup { context in
            context.duration = 0.15
            pillBarView.animator().alphaValue = 1.0
        }
        updateCursor()
    }

    public override func mouseExited(with event: NSEvent) {
        NSAnimationContext.runAnimationGroup { context in
            context.duration = 0.2
            pillBarView.animator().alphaValue = 0.0
        }
        NSCursor.arrow.set()
    }

    public override func cursorUpdate(with event: NSEvent) {
        updateCursor()
    }

    private func updateCursor() {
        if orientation == .horizontal {
            NSCursor.resizeLeftRight.set()
        } else {
            NSCursor.resizeUpDown.set()
        }
    }

    // MARK: - Mouse Drag Interaction

    public override func mouseDown(with event: NSEvent) {
        initialMousePoint = NSEvent.mouseLocation
        updateCursor()
    }

    public override func mouseDragged(with event: NSEvent) {
        guard let initial = initialMousePoint else { return }
        let current = NSEvent.mouseLocation
        let dx = current.x - initial.x
        let dy = current.y - initial.y

        // Normalize delta based on screen scale
        let delta: Double
        if orientation == .horizontal {
            delta = Double(dx) / 1000.0
        } else {
            // Invert dy because AppKit Y increases upwards
            delta = Double(-dy) / 800.0
        }

        if abs(delta) > 0.001 {
            onRatioDelta?(splitNodeID, leftChildIndex, delta)
            initialMousePoint = current
        }
    }

    public override func mouseUp(with event: NSEvent) {
        initialMousePoint = nil
        updateCursor()
    }
}
