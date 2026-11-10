import AppKit
import SpoolKit
import SpoolCore
import SpoolLuaConfig
import SpoolSettings
import SpoolIPC

/// Application Delegate for SpoolApp (macOS GUI MenuBar companion).
///
/// Implements dual interaction:
/// - Communicates with the core daemon via LPC / RPC over Unix Domain Socket (`/tmp/spool.sock`).
/// - If daemon is not running independently, initializes and runs the local TilingCoordinator directly.
@MainActor
public final class AppDelegate: NSObject, NSApplicationDelegate {

    private var statusItem: NSStatusItem?
    private var coordinator: TilingCoordinator?
    private var isConnectedToExternalDaemon = false

    public func applicationDidFinishLaunching(_ notification: Notification) {
        NSApp.setActivationPolicy(.accessory)

        print("🚀 SpoolApp started (Swift + i3wm Refactored)")

        // 1. Check Permissions
        if !SpoolKit.isAccessibilityAuthorized {
            print("⚠️ Accessibility permission not granted. Prompting user...")
            SpoolKit.requestAccessibilityPermission()
        }

        let config = LayoutConfig.load()

        // 2. Check if external `spool` core daemon is already running via LPC
        if IPCClient.isDaemonRunning() {
            print("🔗 Connected to existing Spool core daemon via LPC (/tmp/spool.sock)")
            self.isConnectedToExternalDaemon = true
        } else {
            print("🌲 No external daemon found; running local Spool TilingCoordinator...")
            // Reuse the config read once at the top of this method; no hot reload.
            let coord = TilingCoordinator(config: config)
            self.coordinator = coord
            coord.start()
        }

        // 3. Setup MenuBar Status Item
        setupStatusItem()

        // 4. Setup System-Wide Global Hotkeys (CGEventTap)
        setupGlobalHotkeys(bindings: config.keyBindings)
    }

    public func applicationWillTerminate(_ notification: Notification) {
        GlobalHotkeyManager.shared.stop()
        if !isConnectedToExternalDaemon {
            print("🛑 SpoolApp terminating: performing graceful restore...")
            coordinator?.stop()
        }
    }

    // MARK: - MenuBar Status Item

    private func setupStatusItem() {
        let item = NSStatusBar.system.statusItem(withLength: NSStatusItem.variableLength)
        if let button = item.button {
            button.title = "🪟"
            button.toolTip = "Spool - i3wm Window Manager"
        }

        let menu = NSMenu(title: "Spool")

        let headerItem = NSMenuItem(title: "Spool Window Manager", action: nil, keyEquivalent: "")
        headerItem.isEnabled = false
        menu.addItem(headerItem)

        menu.addItem(NSMenuItem.separator())

        // Toggle Enabled
        let toggleItem = NSMenuItem(title: "Enable Tiling", action: #selector(toggleTiling), keyEquivalent: "t")
        toggleItem.keyEquivalentModifierMask = [.option, .command]
        toggleItem.target = self
        toggleItem.state = .on
        menu.addItem(toggleItem)

        // Retile
        let retileItem = NSMenuItem(title: "Retile Desktop (Dwindle)", action: #selector(retileDesktop), keyEquivalent: "r")
        retileItem.keyEquivalentModifierMask = [.option, .command]
        retileItem.target = self
        menu.addItem(retileItem)

        menu.addItem(NSMenuItem.separator())

        // Navigation Submenu (LPC / RPC driven)
        let navMenu = NSMenu(title: "Navigation")

        let leftItem = NSMenuItem(title: "Focus Left", action: #selector(focusLeft), keyEquivalent: "h")
        leftItem.keyEquivalentModifierMask = [.option, .command]
        leftItem.target = self
        navMenu.addItem(leftItem)

        let rightItem = NSMenuItem(title: "Focus Right", action: #selector(focusRight), keyEquivalent: "l")
        rightItem.keyEquivalentModifierMask = [.option, .command]
        rightItem.target = self
        navMenu.addItem(rightItem)

        let upItem = NSMenuItem(title: "Focus Up", action: #selector(focusUp), keyEquivalent: "k")
        upItem.keyEquivalentModifierMask = [.option, .command]
        upItem.target = self
        navMenu.addItem(upItem)

        let downItem = NSMenuItem(title: "Focus Down", action: #selector(focusDown), keyEquivalent: "j")
        downItem.keyEquivalentModifierMask = [.option, .command]
        downItem.target = self
        navMenu.addItem(downItem)

        navMenu.addItem(NSMenuItem.separator())

        let parentItem = NSMenuItem(title: "Focus Parent (Wrap Bubble)", action: #selector(focusParent), keyEquivalent: "p")
        parentItem.keyEquivalentModifierMask = [.option, .command]
        parentItem.target = self
        navMenu.addItem(parentItem)

        let childItem = NSMenuItem(title: "Focus Child", action: #selector(focusChild), keyEquivalent: "c")
        childItem.keyEquivalentModifierMask = [.option, .command]
        childItem.target = self
        navMenu.addItem(childItem)

        navMenu.addItem(NSMenuItem.separator())

        let focusFloatItem = NSMenuItem(title: "Focus Floating Window", action: #selector(focusFloatingWindow), keyEquivalent: "f")
        focusFloatItem.keyEquivalentModifierMask = [.option, .command]
        focusFloatItem.target = self
        navMenu.addItem(focusFloatItem)

        let focusTileItem = NSMenuItem(title: "Focus Tiling Window", action: #selector(focusTilingWindow), keyEquivalent: "g")
        focusTileItem.keyEquivalentModifierMask = [.option, .command]
        focusTileItem.target = self
        navMenu.addItem(focusTileItem)

        let toggleFloatItem = NSMenuItem(title: "Toggle Floating", action: #selector(toggleFloatingWindowAction), keyEquivalent: "v")
        toggleFloatItem.keyEquivalentModifierMask = [.option, .command]
        toggleFloatItem.target = self
        navMenu.addItem(toggleFloatItem)

        let navSubmenuItem = NSMenuItem(title: "Tree Navigation", action: nil, keyEquivalent: "")
        navSubmenuItem.submenu = navMenu
        menu.addItem(navSubmenuItem)

        menu.addItem(NSMenuItem.separator())

        // Safety recall
        let rescueItem = NSMenuItem(title: "Rescue Offscreen Windows", action: #selector(rescueWindows), keyEquivalent: "")
        rescueItem.target = self
        menu.addItem(rescueItem)

        menu.addItem(NSMenuItem.separator())

        // Quit
        let quitItem = NSMenuItem(title: "Quit Spool", action: #selector(quitApp), keyEquivalent: "q")
        quitItem.target = self
        menu.addItem(quitItem)

        item.menu = menu
        self.statusItem = item
    }

    // MARK: - Actions (LPC / RPC or Local)

    @objc private func toggleTiling(_ sender: NSMenuItem) {
        if IPCClient.isDaemonRunning() {
            let resp = try? IPCClient.call(method: "toggle")
            // `tiling` 现在是真正的布尔载荷，不再读 "enabled"/"paused" 两种词汇。
            sender.state = (resp?.data?["tiling"]?.boolValue == true) ? .on : .off
        } else {
            coordinator?.toggleEnabled()
            sender.state = (coordinator?.isEnabled == true) ? .on : .off
        }
    }

    @objc private func retileDesktop() {
        if IPCClient.isDaemonRunning() {
            _ = try? IPCClient.call(method: "retile")
        } else {
            coordinator?.retileAll()
        }
    }

    @objc private func focusLeft() {
        if IPCClient.isDaemonRunning() {
            _ = try? IPCClient.call(method: "focus", params: ["direction": "left"])
        } else {
            coordinator?.focusLeft()
        }
    }

    @objc private func focusRight() {
        if IPCClient.isDaemonRunning() {
            _ = try? IPCClient.call(method: "focus", params: ["direction": "right"])
        } else {
            coordinator?.focusRight()
        }
    }

    @objc private func focusUp() {
        if IPCClient.isDaemonRunning() {
            _ = try? IPCClient.call(method: "focus", params: ["direction": "up"])
        } else {
            coordinator?.focusUp()
        }
    }

    @objc private func focusDown() {
        if IPCClient.isDaemonRunning() {
            _ = try? IPCClient.call(method: "focus", params: ["direction": "down"])
        } else {
            coordinator?.focusDown()
        }
    }

    @objc private func focusParent() {
        if IPCClient.isDaemonRunning() {
            _ = try? IPCClient.call(method: "focus", params: ["direction": "parent"])
        } else {
            coordinator?.focusParent()
        }
    }

    @objc private func focusChild() {
        if IPCClient.isDaemonRunning() {
            _ = try? IPCClient.call(method: "focus", params: ["direction": "child"])
        } else {
            coordinator?.focusChild()
        }
    }

    @objc private func rescueWindows() {
        if IPCClient.isDaemonRunning() {
            _ = try? IPCClient.call(method: "rescue")
        } else {
            coordinator?.orphanRescue()
        }
    }

    @objc private func quitApp() {
        if IPCClient.isDaemonRunning() {
            _ = try? IPCClient.call(method: "quit")
        } else {
            coordinator?.stop()
        }
        NSApp.terminate(nil)
    }

    // MARK: - Global Hotkeys Dispatcher

    /// Runs a command against the daemon when one is running, else in-process.
    ///
    /// The menu and hotkeys both go through this, so the two paths cannot drift.
    private func callDaemonOrCoordinator(
        method: String,
        params: [String: String],
        local: @escaping (TilingCoordinator) -> Void
    ) {
        if IPCClient.isDaemonRunning() {
            _ = try? IPCClient.call(method: method, params: params)
        } else if let coordinator = coordinator {
            local(coordinator)
        }
    }

    @objc private func focusFloatingWindow() {
        callDaemonOrCoordinator(method: "focus", params: ["direction": "floating"]) { coordinator in
            coordinator.focusFloating()
        }
    }

    @objc private func focusTilingWindow() {
        callDaemonOrCoordinator(method: "focus", params: ["direction": "tiling"]) { coordinator in
            coordinator.focusTiling()
        }
    }

    @objc private func toggleFloatingWindowAction() {
        toggleFloatingWindow()
    }

    /// Moves the focused window between the tiling tree and the floating layer.
    private func toggleFloatingWindow() {
        if IPCClient.isDaemonRunning() {
            _ = try? IPCClient.call(method: "toggleFloating")
        } else {
            coordinator?.toggleFloating()
        }
    }

    private func setupGlobalHotkeys(bindings: [KeyBinding]) {
        let hotkeys = GlobalHotkeyManager.shared
        hotkeys.onAction = { [weak self] action in
            guard let self = self else { return }
            switch action {
            case .retile:
                self.retileDesktop()
            case .focusLeft:
                self.focusLeft()
            case .focusRight:
                self.focusRight()
            case .focusUp:
                self.focusUp()
            case .focusDown:
                self.focusDown()
            case .focusParent:
                self.focusParent()
            case .focusChild:
                self.focusChild()
            case .toggleTiling:
                if let toggleItem = self.statusItem?.menu?.items.first(where: { $0.action == #selector(self.toggleTiling(_:)) }) {
                    self.toggleTiling(toggleItem)
                } else {
                    self.coordinator?.toggleEnabled()
                }
            case .focusFloating:
                self.callDaemonOrCoordinator(method: "focus", params: ["direction": "floating"]) { coordinator in
                    coordinator.focusFloating()
                }
            case .focusTiling:
                self.callDaemonOrCoordinator(method: "focus", params: ["direction": "tiling"]) { coordinator in
                    coordinator.focusTiling()
                }
            case .toggleFloating:
                self.toggleFloatingWindow()
            case .quit:
                self.quitApp()
            }
        }
        hotkeys.setBindings(bindings)
        hotkeys.start()
    }
}

