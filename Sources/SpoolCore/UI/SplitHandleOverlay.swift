import SpoolOS
import AppKit

protocol SplitHandleCursorControlling {
    func push(_ cursor: NSCursor)
    func pop()
    func set(_ cursor: NSCursor)
}

struct SystemSplitHandleCursorController: SplitHandleCursorControlling {
    func push(_ cursor: NSCursor) {
        cursor.push()
    }

    func pop() {
        NSCursor.pop()
    }

    func set(_ cursor: NSCursor) {
        cursor.set()
    }
}

/// The pill view owns both the cursor rect and first-mouse acceptance.
///
/// Calling `NSCursor.set()` only from `mouseEntered` is not enough for a background daemon window: AppKit's
/// cursor arbitration immediately restores the surrounding arrow. A registered cursor rect is the durable
/// answer while the pointer is inside the pill.
private final class SplitHandlePillView: NSView {
    var resizeCursor: NSCursor = .arrow {
        didSet {
            window?.invalidateCursorRects(for: self)
        }
    }

    override func resetCursorRects() {
        addCursorRect(bounds, cursor: resizeCursor)
    }

    override func acceptsFirstMouse(for event: NSEvent?) -> Bool {
        true
    }
}

/// Always-visible Split Handle Window (常驻分割把手)
///
/// Implements `.scratch/layout-core/spec.md` §5:
/// - Its window frame is the pill itself, never the whole Gap.
/// - The visible pill is also the complete hover, cursor and drag hit area.
/// - Idle, hover and drag states stay visible; hover immediately selects the axis resize cursor.
/// - Dragging updates adjacent container ratios while `ContainerTree` enforces `minContainerSize`.
public final class SplitHandleOverlay: NSPanel {

    public let splitNodeID: UUID
    public let leftChildIndex: Int
    public private(set) var orientation: SplitOrientation

    private let handleContainerView: NSView
    private let pillBarView: SplitHandlePillView
    private var trackingArea: NSTrackingArea?

    /// Callbacks invoked during mouse drag interaction.
    public var onRatioDelta: ((UUID, Int, Double) -> Void)?
    public var onDragStateChange: ((Bool) -> Void)?
    public var onDragEnded: (() -> Void)?

    private var previousScreenPoint: NSPoint?
    private var isHovered = false
    private var isDragging = false
    private var cursorIsPushed = false
    var cursorController: any SplitHandleCursorControlling = SystemSplitHandleCursorController()

    /// The pill rectangle this handle was last placed at, or `nil` before the first placement.
    ///
    /// The layout pass runs on every 0.3s tick, so a handle whose bounds did not change must not re-run
    /// `setFrame` or rebuild its tracking area. See `OverlayPlacement`.
    private var placedBounds: Rect?

    var currentPillAlpha: Double {
        Double(pillBarView.alphaValue)
    }

    var handleCursor: NSCursor {
        pillBarView.resizeCursor
    }

    var acceptsFirstMouseForHandle: Bool {
        pillBarView.acceptsFirstMouse(for: nil)
    }

    var isCursorPushed: Bool {
        cursorIsPushed
    }

    public init(
        splitNodeID: UUID,
        leftChildIndex: Int,
        orientation: SplitOrientation
    ) {
        self.splitNodeID = splitNodeID
        self.leftChildIndex = leftChildIndex
        self.orientation = orientation

        self.handleContainerView = NSView()
        self.pillBarView = SplitHandlePillView()

        super.init(
            contentRect: .zero,
            styleMask: [.borderless, .nonactivatingPanel],
            backing: .buffered,
            defer: false
        )

        self.isOpaque = false
        self.backgroundColor = .clear
        self.hasShadow = false
        self.level = .floating
        self.isFloatingPanel = true
        self.becomesKeyOnlyIfNeeded = true
        // Each Space owns its own handles. `.canJoinAllSpaces` would leave a visible, out-of-date pill on the
        // destination Space before the next layout pass catches up.
        self.collectionBehavior = [.transient, .ignoresCycle]
        self.acceptsMouseMovedEvents = true
        SkyLightBridge.enableCursorUpdatesInBackground()

        setupViewHierarchy()
    }

    private func setupViewHierarchy() {
        handleContainerView.wantsLayer = true
        pillBarView.wantsLayer = true

        if let pillLayer = pillBarView.layer {
            pillLayer.backgroundColor = NSColor.labelColor.cgColor
            pillLayer.cornerRadius = SplitHandleMetrics.thickness / 2.0
            pillLayer.masksToBounds = true
        }

        pillBarView.alphaValue = CGFloat(SplitHandleMetrics.idleAlpha)
        pillBarView.resizeCursor = Self.resizeCursor(for: orientation)
        pillBarView.autoresizingMask = [.width, .height]
        handleContainerView.addSubview(pillBarView)
        self.contentView = handleContainerView
    }

    /// Positions the handle so its window and hit area are exactly the visible pill.
    ///
    /// The flip constant arrives with `geometry`; this window never reads a screen list.
    func update(handleBounds: Rect, geometry: ScreenGeometry) {
        guard OverlayPlacement.needsPlacing(current: placedBounds, isVisible: isVisible, next: handleBounds) else {
            return
        }
        let appKitFrame = geometry.appKitRect(for: handleBounds)

        // Recorded only after the geometry proved the placement can happen: a handle that could not be
        // placed yet must still be placed on the next tick.
        placedBounds = handleBounds

        self.setFrame(appKitFrame.cgRect, display: true, animate: false)
        pillBarView.frame = handleContainerView.bounds
        self.invalidateCursorRects(for: pillBarView)

        if let oldTracking = trackingArea {
            handleContainerView.removeTrackingArea(oldTracking)
        }
        let tracking = NSTrackingArea(
            rect: handleContainerView.bounds,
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

    func updateOrientation(_ orientation: SplitOrientation) {
        self.orientation = orientation
        pillBarView.resizeCursor = Self.resizeCursor(for: orientation)
        if cursorIsPushed {
            popCursor()
            updateCursor()
        }
    }

    func cancelDragging() {
        guard isDragging else { return }
        isDragging = false
        previousScreenPoint = nil
        if !isHovered {
            restoreArrowCursor()
        }
        onDragStateChange?(false)
    }

    // MARK: - Hover Events & Cursor Management

    public override func mouseEntered(with event: NSEvent) {
        isHovered = true
        renderAppearance(animated: true)
        updateCursor()
    }

    public override func mouseExited(with event: NSEvent) {
        isHovered = false
        if !isDragging {
            renderAppearance(animated: true)
            restoreArrowCursor()
        }
    }

    public override func cursorUpdate(with event: NSEvent) {
        isHovered = true
        updateCursor()
    }

    private func renderAppearance(animated: Bool) {
        let alpha = CGFloat(SplitHandleMetrics.alpha(isHovered: isHovered, isDragging: isDragging))
        guard animated else {
            pillBarView.alphaValue = alpha
            return
        }
        NSAnimationContext.runAnimationGroup { context in
            context.duration = isHovered ? 0.12 : 0.18
            pillBarView.animator().alphaValue = alpha
        }
    }

    private func updateCursor() {
        let cursor = Self.resizeCursor(for: orientation)
        pillBarView.resizeCursor = cursor
        if !cursorIsPushed {
            cursorController.push(cursor)
            cursorIsPushed = true
        }
        cursorController.set(cursor)

        // Some inactive panels apply the cursor only after AppKit finishes dispatching the current tracking
        // event. Reassert once on the next main-loop turn so the hardware cursor does not snap back to arrow.
        DispatchQueue.main.async { [weak self] in
            guard let self, self.isHovered || self.isDragging else { return }
            self.cursorController.set(cursor)
        }
    }

    private func popCursor() {
        guard cursorIsPushed else { return }
        cursorController.pop()
        cursorIsPushed = false
    }

    private func restoreArrowCursor() {
        popCursor()
        cursorController.set(.arrow)
    }

    static func resizeCursor(for orientation: SplitOrientation) -> NSCursor {
        if orientation == .horizontal {
            return .resizeLeftRight
        } else {
            return .resizeUpDown
        }
    }

    // MARK: - Mouse Drag Interaction

    public override func mouseDown(with event: NSEvent) {
        if !isDragging {
            isDragging = true
            onDragStateChange?(true)
        }
        previousScreenPoint = convertPoint(toScreen: event.locationInWindow)
        isHovered = true
        renderAppearance(animated: false)
        updateCursor()
    }

    public override func mouseDragged(with event: NSEvent) {
        guard let previous = previousScreenPoint else { return }
        let current = convertPoint(toScreen: event.locationInWindow)
        let delta = SplitHandleMetrics.ratioDelta(
            from: previous,
            to: current,
            orientation: orientation
        )

        if abs(delta) > 0.000_01 {
            onRatioDelta?(splitNodeID, leftChildIndex, delta)
            previousScreenPoint = current
        }
    }

    public override func mouseUp(with event: NSEvent) {
        let wasDragging = isDragging
        isDragging = false
        previousScreenPoint = nil
        isHovered = handleContainerView.bounds.contains(event.locationInWindow)
        renderAppearance(animated: false)
        if isHovered {
            updateCursor()
        } else {
            restoreArrowCursor()
        }
        if wasDragging {
            onDragEnded?()
            onDragStateChange?(false)
        }
    }

    public override func orderOut(_ sender: Any?) {
        restoreArrowCursor()
        super.orderOut(sender)
    }
}
