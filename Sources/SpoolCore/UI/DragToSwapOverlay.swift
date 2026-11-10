import SpoolKit
import AppKit

/// Drag to Swap Drop Target Overlay Window
///
/// Implements `.scratch/layout-core/spec.md` §4.4:
/// - Appears over the destination container when a window or proxy is dragged over it.
/// - Shows a frosted glass preview aura with an accent border confirming drop readiness.
public final class DragToSwapOverlay: NSWindow {

    private let effectView: NSVisualEffectView
    private let targetAuraView: NSView

    public init() {
        self.effectView = NSVisualEffectView()
        self.targetAuraView = NSView()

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
        self.level = .floating
        self.collectionBehavior = [.canJoinAllSpaces, .transient]

        setupViewHierarchy()
    }

    private func setupViewHierarchy() {
        effectView.blendingMode = .behindWindow
        effectView.material = .hudWindow
        effectView.state = .active
        effectView.wantsLayer = true
        effectView.layer?.cornerRadius = 12.0
        effectView.layer?.masksToBounds = true

        targetAuraView.wantsLayer = true
        if let layer = targetAuraView.layer {
            layer.cornerRadius = 12.0
            layer.masksToBounds = true
            layer.borderWidth = 2.0
            layer.borderColor = NSColor.controlAccentColor.cgColor
            layer.backgroundColor = NSColor.controlAccentColor.withAlphaComponent(0.15).cgColor
        }

        effectView.addSubview(targetAuraView)
        self.contentView = effectView
    }

    /// Highlights the specified container rectangle as an active drop target.
    public func highlight(containerRect: Rect) {
        guard let primaryScreen = NSScreen.screens.first else { return }
        let primaryHeight = primaryScreen.frame.height
        let appKitOriginY = primaryHeight - (containerRect.y + containerRect.height)

        let appKitFrame = NSRect(
            x: containerRect.x,
            y: appKitOriginY,
            width: containerRect.width,
            height: containerRect.height
        )

        self.setFrame(appKitFrame, display: true, animate: false)
        targetAuraView.frame = effectView.bounds

        if !self.isVisible {
            self.orderFront(nil)
        }
    }

    public func hide() {
        self.orderOut(nil)
    }
}
