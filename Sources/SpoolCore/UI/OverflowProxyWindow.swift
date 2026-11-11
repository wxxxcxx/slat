import SpoolOS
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

    /// 读指针位置的闭包，由引擎注入；指针直接以引擎坐标返回，窗口自己不做 AppKit 翻转。
    public var pointerLocation: (() -> Point)?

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
        // `.transient` 是 `.managed` / `.transient` / `.stationary` 三者中唯一"不进 Mission Control"的一
        // 位（`NSWindow.h`：三者至多选一，都不选时按 level 决定，`.normal` 落到 `.managed`，于是替身会
        // 作为普通窗口出现在 Mission Control 的铺排里，也会被系统随活动 Space 搬来搬去）。
        //
        // 不加"加入所有 Space"的那一位：替身替的是**一个** Space 上的真实窗口，跨 Space 出现是错的。
        // 不换成 `NSPanel`：面板默认 `hidesOnDeactivate = true`，应用失活时会把替身全藏起来，而"用户
        // 切到别的应用"正是替身必须留在场上的时刻。
        self.collectionBehavior = [.transient, .ignoresCycle]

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

    /// 摆到引擎坐标系的 `rect`，并显示 `content` 指定的那一态。
    ///
    /// 只渲染，不决定可见性：`orderFront` 由 `SystemStandInPresenter` 在呈现之后做，于是"呈现"
    /// 这件事在事件日志里只出现一次，而不是窗口内部和调用方各来一次。
    func update(
        content: StandInContent,
        at rect: Rect,
        geometry: ScreenGeometry
    ) {
        let appKitFrame = geometry.appKitRect(for: rect)
        self.setFrame(appKitFrame.cgRect, display: true, animate: false)

        // Layout internal views
        let bounds = effectView.bounds
        snapshotImageView.frame = bounds

        let iconSize: CGFloat = min(48.0, min(bounds.width, bounds.height) * 0.4)
        let iconOriginX = (bounds.width - iconSize) / 2.0
        let iconOriginY = (bounds.height - iconSize) / 2.0 + 8.0
        iconImageView.frame = NSRect(x: iconOriginX, y: iconOriginY, width: iconSize, height: iconSize)

        titleLabel.frame = NSRect(x: 10, y: iconOriginY - 20.0, width: bounds.width - 20, height: 16)

        switch content {
        case .snapshot(let screenshot):
            snapshotImageView.isHidden = false
            if let screenshot {
                snapshotImageView.image = screenshot.asNSImage()
            }
            titleLabel.isHidden = bounds.height < 100
        case .iconOnly:
            snapshotImageView.isHidden = true
            titleLabel.isHidden = bounds.height < 100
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
            guard let pointerLocation else { return }
            onDragChanged?(pointerLocation())
        }
    }

    public override func mouseUp(with event: NSEvent) {
        if isDragging {
            guard let pointerLocation else { return }
            onDragEnded?(pointerLocation())
        }
        isDragging = false
        initialDragLocation = nil
    }
}
