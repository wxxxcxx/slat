import AppKit

/// Seam for showing and dismissing the Accessibility permission guide window.
/// Tests substitute a recording presenter so no real AppKit window is opened.
@MainActor
protocol PermissionGuidePresenting: AnyObject {
    var isVisible: Bool { get }
    func show(
        onOpenSettings: @escaping @MainActor () -> Void,
        onCheckNow: @escaping @MainActor () -> Bool,
        onQuit: @escaping @MainActor () -> Void
    )
    func dismiss()
}

/// Native macOS window guiding the user to enable Accessibility permission for
/// Spool in System Settings, with automatic 1-second polling so the window
/// closes and starts `spool` as soon as permission is granted.
@MainActor
final class LivePermissionGuidePresenter: NSObject, PermissionGuidePresenting, NSWindowDelegate {
    private var window: NSWindow?
    private weak var statusLabel: NSTextField?
    private var pollTimer: Timer?

    private var onOpenSettings: (@MainActor () -> Void)?
    private var onCheckNow: (@MainActor () -> Bool)?
    private var onQuit: (@MainActor () -> Void)?

    var isVisible: Bool {
        window?.isVisible == true
    }

    func show(
        onOpenSettings: @escaping @MainActor () -> Void,
        onCheckNow: @escaping @MainActor () -> Bool,
        onQuit: @escaping @MainActor () -> Void
    ) {
        self.onOpenSettings = onOpenSettings
        self.onCheckNow = onCheckNow
        self.onQuit = onQuit

        if let existing = window {
            existing.makeKeyAndOrderFront(nil)
            NSApp.activate(ignoringOtherApps: true)
            startPolling()
            return
        }

        let panel = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 440, height: 260),
            styleMask: [.titled, .closable],
            backing: .buffered,
            defer: false
        )
        panel.title = "Spool 需要辅助功能权限"
        panel.isReleasedWhenClosed = false
        panel.center()
        panel.level = .floating
        panel.delegate = self
        panel.contentView = makeContentView()

        self.window = panel
        panel.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)
        startPolling()
    }

    func dismiss() {
        stopPolling()
        window?.orderOut(nil)
        window = nil
        statusLabel = nil
    }

    func windowWillClose(_ notification: Notification) {
        stopPolling()
    }

    private func makeContentView() -> NSView {
        let root = NSView(frame: NSRect(x: 0, y: 0, width: 440, height: 260))

        let iconView = NSImageView()
        iconView.translatesAutoresizingMaskIntoConstraints = false
        if let symbol = NSImage(
            systemSymbolName: "lock.shield",
            accessibilityDescription: "辅助功能权限"
        ) {
            let config = NSImage.SymbolConfiguration(pointSize: 36, weight: .regular)
            iconView.image = symbol.withSymbolConfiguration(config)
            iconView.contentTintColor = .controlAccentColor
        }

        let titleLabel = NSTextField(labelWithString: "需要「辅助功能」权限")
        titleLabel.translatesAutoresizingMaskIntoConstraints = false
        titleLabel.font = .boldSystemFont(ofSize: 16)

        let bodyLabel = NSTextField(
            wrappingLabelWithString:
                "Spool 需要辅助功能权限来自动管理窗口布局并响应全局快捷键。\n\n"
                + "请点击下方「打开系统设置」，在「隐私与安全性 → 辅助功能」中开启 Spool。"
                + "授权完成后，此窗口会自动关闭并启动 Spool。"
        )
        bodyLabel.translatesAutoresizingMaskIntoConstraints = false
        bodyLabel.font = .systemFont(ofSize: 13)
        bodyLabel.textColor = .secondaryLabelColor

        let hintLabel = NSTextField(labelWithString: "正在等待授权…")
        hintLabel.translatesAutoresizingMaskIntoConstraints = false
        hintLabel.font = .systemFont(ofSize: 12)
        hintLabel.textColor = .tertiaryLabelColor
        self.statusLabel = hintLabel

        let openButton = NSButton(
            title: "打开系统设置",
            target: self,
            action: #selector(handleOpenSettings)
        )
        openButton.translatesAutoresizingMaskIntoConstraints = false
        openButton.bezelStyle = .rounded
        openButton.keyEquivalent = "\r"

        let checkButton = NSButton(
            title: "重新检查",
            target: self,
            action: #selector(handleCheckNow)
        )
        checkButton.translatesAutoresizingMaskIntoConstraints = false
        checkButton.bezelStyle = .rounded

        let quitButton = NSButton(
            title: "退出",
            target: self,
            action: #selector(handleQuit)
        )
        quitButton.translatesAutoresizingMaskIntoConstraints = false
        quitButton.bezelStyle = .rounded

        let buttonRow = NSStackView(views: [quitButton, NSView(), checkButton, openButton])
        buttonRow.translatesAutoresizingMaskIntoConstraints = false
        buttonRow.orientation = .horizontal
        buttonRow.spacing = 8

        root.addSubview(iconView)
        root.addSubview(titleLabel)
        root.addSubview(bodyLabel)
        root.addSubview(hintLabel)
        root.addSubview(buttonRow)

        NSLayoutConstraint.activate([
            iconView.leadingAnchor.constraint(equalTo: root.leadingAnchor, constant: 24),
            iconView.topAnchor.constraint(equalTo: root.topAnchor, constant: 24),
            iconView.widthAnchor.constraint(equalToConstant: 44),
            iconView.heightAnchor.constraint(equalToConstant: 44),

            titleLabel.leadingAnchor.constraint(equalTo: iconView.trailingAnchor, constant: 16),
            titleLabel.trailingAnchor.constraint(equalTo: root.trailingAnchor, constant: -24),
            titleLabel.topAnchor.constraint(equalTo: root.topAnchor, constant: 26),

            bodyLabel.leadingAnchor.constraint(equalTo: titleLabel.leadingAnchor),
            bodyLabel.trailingAnchor.constraint(equalTo: root.trailingAnchor, constant: -24),
            bodyLabel.topAnchor.constraint(equalTo: titleLabel.bottomAnchor, constant: 10),

            hintLabel.leadingAnchor.constraint(equalTo: titleLabel.leadingAnchor),
            hintLabel.trailingAnchor.constraint(equalTo: root.trailingAnchor, constant: -24),
            hintLabel.topAnchor.constraint(equalTo: bodyLabel.bottomAnchor, constant: 14),

            buttonRow.leadingAnchor.constraint(equalTo: root.leadingAnchor, constant: 24),
            buttonRow.trailingAnchor.constraint(equalTo: root.trailingAnchor, constant: -24),
            buttonRow.bottomAnchor.constraint(equalTo: root.bottomAnchor, constant: -20),
        ])

        return root
    }

    private func startPolling() {
        guard pollTimer == nil else { return }
        let timer = Timer(timeInterval: 1.0, repeats: true) { [weak self] _ in
            MainActor.assumeIsolated {
                guard let self, let onCheckNow = self.onCheckNow else { return }
                if onCheckNow() {
                    self.dismiss()
                }
            }
        }
        RunLoop.main.add(timer, forMode: .common)
        pollTimer = timer
    }

    private func stopPolling() {
        pollTimer?.invalidate()
        pollTimer = nil
    }

    @objc private func handleOpenSettings() {
        onOpenSettings?()
    }

    @objc private func handleCheckNow() {
        guard let onCheckNow else { return }
        if onCheckNow() {
            dismiss()
        } else {
            statusLabel?.stringValue = "尚未检测到权限，请在「辅助功能」中开启 Spool 后重试。"
            statusLabel?.textColor = .systemOrange
        }
    }

    @objc private func handleQuit() {
        onQuit?()
    }
}
