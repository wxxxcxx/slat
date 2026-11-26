import AppKit
import Testing
@testable import SpoolAppCore
@testable import SpoolIPCClient

@MainActor
private final class RecordingMenuRPCTransport: MenuRPCTransport {
    var running: Bool
    var requests: [RPCRequest] = []
    var timeouts: [Int] = []
    var shouldFail = false
    var statusData: RPCValue = .object([
        "tilingEnabled": .bool(false),
        "effectiveTilingEnabled": .bool(false),
        "pauseReason": "none",
    ])

    init(running: Bool = true) {
        self.running = running
    }

    func isDaemonRunning() -> Bool { running }

    func send(_ request: RPCRequest, timeoutSeconds: Int) throws -> RPCResponse {
        requests.append(request)
        timeouts.append(timeoutSeconds)
        if shouldFail {
            throw POSIXError(.ETIMEDOUT)
        }
        return RPCResponse.ok(
            id: request.id,
            data: statusData
        )
    }
}

@MainActor
private final class RecordingDaemonLifecycle: DaemonLifecycleController {
    var launchCount = 0
    var forgetCount = 0
    var ownedDaemonRunning = false
    var onLaunch: () -> Void = {}

    func launch() throws {
        launchCount += 1
        ownedDaemonRunning = true
        onLaunch()
    }

    func isOwnedDaemonRunning() -> Bool { ownedDaemonRunning }

    func forgetExitedProcess() {
        forgetCount += 1
    }
}

@Suite("Menu bar commands")
@MainActor
struct MenuTests {
    @Test("the refresh menu item is Reconcile and sends the reconcile RPC")
    func reconcileMenuItemSendsRPC() throws {
        let transport = RecordingMenuRPCTransport()
        let delegate = AppDelegate(transport: transport)
        let menu = delegate.makeMenu()

        let item = try #require(menu.items.first { $0.title == "Reconcile" })
        #expect(!menu.items.contains { $0.title.contains("Retile") })
        #expect(item.keyEquivalent == "r")
        #expect(item.keyEquivalentModifierMask == [.option, .command])

        let target = try #require(item.target as? NSObject)
        let action = try #require(item.action)
        #expect(target.responds(to: action))
        target.perform(action, with: item)

        #expect(transport.requests.map(\.method) == [RPCMethod.reconcile.rawValue])
    }

    @Test("Stop uses quit with the restore timeout; Start launches and probes status")
    func startStopLifecycleFromMenu() throws {
        let transport = RecordingMenuRPCTransport(running: false)
        let lifecycle = RecordingDaemonLifecycle()
        lifecycle.onLaunch = { transport.running = true }
        let delegate = AppDelegate(
            transport: transport,
            lifecycleController: lifecycle
        )
        let menu = delegate.makeMenu()

        performMenuItem("Start Daemon", in: menu)
        #expect(lifecycle.launchCount == 1)
        #expect(transport.requests.map(\.method) == [RPCMethod.status.rawValue])
        #expect(transport.timeouts == [3])
        #expect(menu.items.contains { $0.title == "Daemon: running" })

        performMenuItem("Stop Daemon", in: menu)
        #expect(transport.requests.map(\.method) == [
            RPCMethod.status.rawValue,
            RPCMethod.quit.rawValue,
        ])
        #expect(transport.timeouts == [3, 30])
        #expect(lifecycle.forgetCount == 1)
        #expect(menu.items.contains { $0.title == "Daemon: not running" })
    }

    @Test("a three-second status timeout changes the menu to not running")
    func statusTimeoutMarksNotRunning() throws {
        let transport = RecordingMenuRPCTransport(running: false)
        let lifecycle = RecordingDaemonLifecycle()
        lifecycle.onLaunch = { transport.running = true }
        let delegate = AppDelegate(
            transport: transport,
            lifecycleController: lifecycle
        )
        let menu = delegate.makeMenu()
        performMenuItem("Start Daemon", in: menu)
        #expect(menu.items.contains { $0.title == "Daemon: running" })

        transport.shouldFail = true
        performMenuItem("Reconcile", in: menu)

        #expect(transport.timeouts.last == 3)
        #expect(menu.items.contains { $0.title == "Daemon: not running" })
    }

    @Test("App exit quits only the daemon this App launched, through IPC")
    func appExitUsesIPCOnlyForOwnedDaemon() throws {
        let ownedTransport = RecordingMenuRPCTransport(running: false)
        let lifecycle = RecordingDaemonLifecycle()
        lifecycle.onLaunch = { ownedTransport.running = true }
        let owned = AppDelegate(transport: ownedTransport, lifecycleController: lifecycle)
        _ = owned.makeMenu()
        performMenuItem("Start Daemon", in: owned.makeMenu())

        #expect(owned.applicationShouldTerminate(NSApplication.shared) == .terminateNow)
        #expect(ownedTransport.requests.map(\.method).suffix(2) == [
            RPCMethod.status.rawValue,
            RPCMethod.quit.rawValue,
        ])
        #expect(ownedTransport.timeouts.last == 30)

        let externalTransport = RecordingMenuRPCTransport(running: true)
        let external = AppDelegate(
            transport: externalTransport,
            lifecycleController: RecordingDaemonLifecycle()
        )
        _ = external.makeMenu()
        #expect(external.applicationShouldTerminate(NSApplication.shared) == .terminateNow)
        #expect(externalTransport.requests.isEmpty)
    }

    @Test("toggle and rescue menu items use the canonical RPC methods")
    func directActionMenuItemsSendRPC() throws {
        let transport = RecordingMenuRPCTransport()
        let delegate = AppDelegate(transport: transport)
        let menu = delegate.makeMenu()

        performMenuItem("Enable Tiling", in: menu)
        performMenuItem("Rescue Offscreen Windows", in: menu)

        #expect(transport.requests.map(\.method) == [
            RPCMethod.toggle.rawValue,
            RPCMethod.rescue.rawValue,
        ])
        #expect(transport.timeouts == [3, 3])
        #expect(menu.items.contains { $0.title == "Quit Spool" && $0.action != nil })
    }

    @Test("Stage Manager pause is displayed from status and disables layout actions")
    func stageManagerPauseUpdatesMenuFromIPC() throws {
        let transport = RecordingMenuRPCTransport(running: true)
        transport.statusData = .object([
            "tilingEnabled": .bool(true),
            "effectiveTilingEnabled": .bool(false),
            "pauseReason": "stageManager",
        ])
        let delegate = AppDelegate(transport: transport)
        let menu = delegate.makeMenu()

        performMenuItem("Start Daemon", in: menu)

        #expect(menu.autoenablesItems == false)
        #expect(menu.items.contains { $0.title == "暂停（Stage Manager）" })
        #expect(try #require(menu.items.first { $0.title == "Enable Tiling" }).state == .on)
        #expect(!(try #require(menu.items.first { $0.title == "Reconcile" }).isEnabled))
        #expect(!(try #require(menu.items.first { $0.title == "Window Chain" }).isEnabled))
        #expect(!(try #require(menu.items.first { $0.title == "Rescue Offscreen Windows" }).isEnabled))

        transport.statusData = .object([
            "tilingEnabled": .bool(true),
            "effectiveTilingEnabled": .bool(true),
            "pauseReason": "none",
        ])
        performMenuItem("Start Daemon", in: menu)

        #expect(menu.items.contains { $0.title == "Daemon: running" })
        #expect(try #require(menu.items.first { $0.title == "Reconcile" }).isEnabled)
        #expect(try #require(menu.items.first { $0.title == "Window Chain" }).isEnabled)
        #expect(try #require(menu.items.first { $0.title == "Rescue Offscreen Windows" }).isEnabled)
    }

    @Test("background status failures stop a stale running menu")
    func backgroundStatusFailureMarksDaemonNotRunning() async throws {
        let transport = RecordingMenuRPCTransport(running: true)
        let delegate = AppDelegate(transport: transport)
        let menu = delegate.makeMenu()
        performMenuItem("Start Daemon", in: menu)
        #expect(menu.items.contains { $0.title == "Daemon: running" })

        delegate.refreshStatusInBackgroundForTesting(
            socketPath: "/tmp/spool-missing-\(UUID().uuidString).sock"
        )
        try await Task.sleep(for: .milliseconds(100))

        #expect(menu.items.contains { $0.title == "Daemon: not running" })
        #expect(try #require(menu.items.first { $0.title == "Enable Tiling" }).state == .off)
    }

    @Test("navigation menu focus actions send the existing focus RPC directions")
    func focusMenuItemsSendRPC() throws {
        let transport = RecordingMenuRPCTransport()
        let delegate = AppDelegate(transport: transport)
        let menu = delegate.makeMenu()
        let navigation = try #require(menu.items.first { $0.title == "Window Chain" }?.submenu)
        let actions = [
            ("Focus Left", "left"),
            ("Focus Right", "right"),
            ("Focus Up", "up"),
            ("Focus Down", "down"),
            ("Focus Previous", "prev"),
            ("Focus Next", "next"),
            ("Focus First", "first"),
            ("Focus Last", "last"),
            ("Focus Floating Window", "floating"),
            ("Focus Tiling Window", "tiling"),
        ]

        for (title, _) in actions {
            performMenuItem(title, in: navigation)
        }

        #expect(transport.requests.map(\.method) == Array(repeating: RPCMethod.focus.rawValue, count: actions.count))
        #expect(transport.requests.compactMap { $0.params?["direction"] } == actions.map(\.1))
    }

    @Test("chain reorder menu actions use the layout RPC")
    func chainReorderMenuItemsSendLayoutRPC() throws {
        let transport = RecordingMenuRPCTransport()
        let delegate = AppDelegate(transport: transport)
        let menu = delegate.makeMenu()
        let navigation = try #require(menu.items.first { $0.title == "Window Chain" }?.submenu)
        let actions = [
            ("Swap Focused Left", ["operation": "swap", "direction": "left"]),
            ("Swap Focused Right", ["operation": "swap", "direction": "right"]),
            ("Swap Focused Up", ["operation": "swap", "direction": "up"]),
            ("Swap Focused Down", ["operation": "swap", "direction": "down"]),
            ("Move Focused to First Slot", ["operation": "insert", "edge": "first"]),
            ("Move Focused to Last Slot", ["operation": "insert", "edge": "last"]),
        ]

        for (title, _) in actions {
            performMenuItem(title, in: navigation)
        }

        #expect(transport.requests.map(\.method) == Array(repeating: RPCMethod.layout.rawValue, count: actions.count))
        #expect(transport.requests.compactMap(\.params) == actions.map(\.1))
    }

    private func performMenuItem(_ title: String, in menu: NSMenu) {
        guard let item = menu.items.first(where: { $0.title == title }) else {
            Issue.record("missing menu item: \(title)")
            return
        }
        NSApplication.shared.sendAction(item.action!, to: item.target, from: item)
    }
}
