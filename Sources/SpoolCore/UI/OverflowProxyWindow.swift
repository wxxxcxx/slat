import SpoolKit
import AppKit

/// Overflow Proxy Window (超限代理窗口)
///
/// Implements .scratch/layout-core/spec.md §3 & §4.1:
/// - Renders on-screen at `containerRect` when the real window is parked offscreen below minimum dimensions.
/// - State 3 (Blur Snapshot Proxy): Displays live blurred snapshot (stretched at 120fps during UI resize, seamlessly replaced by background worker) with centered application icon.
/// - State 4 (Icon-Only Proxy): Displays frosted glass background + centered application icon.
/// - Supports mouse drag gestures to swap container locations (Drag to Swap).
public final class OverflowProxyWindow: NSWindow {

    public let windowID: WindowID
    public let pid: ProcessID

    private let effectView: NSVisualEffectView
    private let snapshotImageView: NSImageView
    private let iconImageView: NSImageView
    private let titleLabel: NSTextField

    /// Callback triggered when the user starts dragging this proxy window (for Drag to Swap).
    public var onDragChanged: ((Point) -> Void)?
    public var onDragEnded: ((Point) -> Void)?
    public var onClicked: (() -> Void)?

    private var initialDragLocation: NSPoint?
    private var isDragging = false

    public init(windowID: WindowID, pid: ProcessID) {
        self.windowID = windowID
        self.pid = pid

        self.effectView = NSVisualEffectView()
        self.snapshotImageView = NSImageView()
        self.iconImageView = NSImageView()
        self.titleLabel = NSTextField(labelWithString: "")

        super.init(
            contentRect: .zero,
            styleMask: [.borderless],
            backing: .buffered,
            defer: false
        )

        self.isOpaque = false
        self.backgroundColor = .clear
        self.hasShadow = true
        self.level = .normal
        self.collectionBehavior = [.ignoresCycle]

        setupViewHierarchy()
        loadAppIcon()
    }

    private func setupViewHierarchy() {
        effectView.blendingMode = .behindWindow
        effectView.material = .hudWindow
        effectView.state = .active
        effectView.wantsLayer = true
        effectView.layer?.cornerRadius = 10.0
        effectView.layer?.masksToBounds = true
        effectView.layer?.borderWidth = 1.0
        effectView.layer?.borderColor = NSColor.white.withAlphaComponent(0.2).cgColor

        // Snapshot Image View (stretched during dragging)
        snapshotImageView.imageScaling = .scaleAxesIndependently
        snapshotImageView.wantsLayer = true
        snapshotImageView.layer?.cornerRadius = 10.0
        snapshotImageView.layer?.masksToBounds = true
        snapshotImageView.layer?.opacity = 0.85
        effectView.addSubview(snapshotImageView)

        // Centered App Icon
        iconImageView.imageScaling = .scaleProportionallyUpOrDown
        iconImageView.wantsLayer = true
        effectView.addSubview(iconImageView)

        // Title Label
        titleLabel.alignment = .center
        titleLabel.textColor = .secondaryLabelColor
        titleLabel.font = NSFont.systemFont(ofSize: 11, weight: .medium)
        effectView.addSubview(titleLabel)

        self.contentView = effectView
    }

    private func loadAppIcon() {
        if let app = NSRunningApplication(processIdentifier: pid.rawValue) {
            iconImageView.image = app.icon
            titleLabel.stringValue = app.localizedName ?? "App"
        }
    }

    /// Updates the proxy window geometry and displays either State 3 (snapshot) or State 4 (icon-only).
    public func update(
        state: WindowTileState,
        config: LayoutConfig
    ) {
        let targetRect = state.targetFrame

        guard let primaryScreen = NSScreen.screens.first else { return }
        let primaryHeight = primaryScreen.frame.height
        let appKitOriginY = primaryHeight - (targetRect.y + targetRect.height)

        let appKitFrame = NSRect(
            x: targetRect.x,
            y: appKitOriginY,
            width: targetRect.width,
            height: targetRect.height
        )

        self.setFrame(appKitFrame, display: true, animate: false)

        // Layout internal views
        let bounds = effectView.bounds
        snapshotImageView.frame = bounds

        let iconSize: CGFloat = min(48.0, min(bounds.width, bounds.height) * 0.4)
        let iconOriginX = (bounds.width - iconSize) / 2.0
        let iconOriginY = (bounds.height - iconSize) / 2.0 + 8.0
        iconImageView.frame = NSRect(x: iconOriginX, y: iconOriginY, width: iconSize, height: iconSize)

        titleLabel.frame = NSRect(x: 10, y: iconOriginY - 20.0, width: bounds.width - 20, height: 16)

        switch state {
        case .blurSnapshotProxy:
            snapshotImageView.isHidden = false
            titleLabel.isHidden = bounds.height < 100
        case .iconOnlyProxy:
            snapshotImageView.isHidden = true
            titleLabel.isHidden = bounds.height < 100
        default:
            break
        }

        if !self.isVisible {
            self.orderFront(nil)
        }
    }

    /// Pushes a fresh screenshot from the background snapshot worker.
    public func updateSnapshot(_ screenshot: WindowScreenshot) {
        DispatchQueue.main.async { [weak self] in
            guard let self = self else { return }
            self.snapshotImageView.image = screenshot.asNSImage()
        }
    }

    // MARK: - Mouse Event Handling (Drag to Swap & Focus)

    public override func mouseDown(with event: NSEvent) {
        initialDragLocation = event.locationInWindow
        isDragging = false
        onClicked?()
    }

    public override func mouseDragged(with event: NSEvent) {
        guard let initial = initialDragLocation else { return }
        let current = event.locationInWindow
        let dx = current.x - initial.x
        let dy = current.y - initial.y

        if abs(dx) > 4 || abs(dy) > 4 {
            isDragging = true
        }

        if isDragging {
            let screenPoint = NSEvent.mouseLocation
            guard let primaryScreen = NSScreen.screens.first else { return }
            let topY = primaryScreen.frame.height - screenPoint.y
            onDragChanged?(Point(x: Double(screenPoint.x), y: Double(topY)))
        }
    }

    public override func mouseUp(with event: NSEvent) {
        if isDragging {
            let screenPoint = NSEvent.mouseLocation
            guard let primaryScreen = NSScreen.screens.first else { return }
            let topY = primaryScreen.frame.height - screenPoint.y
            onDragEnded?(Point(x: Double(screenPoint.x), y: Double(topY)))
        }
        isDragging = false
        initialDragLocation = nil
    }
}
