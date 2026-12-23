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
    var onQuit: () -> Void = {}
    var statusData: RPCValue = .object([
        "tilingEnabled": .bool(true),
        "effectiveTilingEnabled": .bool(true),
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
        if request.method == RPCMethod.quit.rawValue {
            onQuit()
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
        ownedDaemonRunning = false
    }
}

@MainActor
private final class RecordingPermissionChecker: AccessibilityPermissionChecking {
    var trusted: Bool
    var promptHistory: [Bool] = []
    var openSettingsCount = 0

    init(trusted: Bool = true) {
        self.trusted = trusted
    }

    func isTrusted(prompt: Bool) -> Bool {
        promptHistory.append(prompt)
        return trusted
    }

    func openAccessibilitySettings() {
        openSettingsCount += 1
    }
}

@MainActor
private final class RecordingPermissionGuide: PermissionGuidePresenting {
    var isVisible = false
    var showCount = 0
    var dismissCount = 0
    var onOpenSettings: (@MainActor () -> Void)?
    var onCheckNow: (@MainActor () -> Bool)?
    var onQuit: (@MainActor () -> Void)?

    func show(
        onOpenSettings: @escaping @MainActor () -> Void,
        onCheckNow: @escaping @MainActor () -> Bool,
        onQuit: @escaping @MainActor () -> Void
    ) {
        isVisible = true
        showCount += 1
        self.onOpenSettings = onOpenSettings
        self.onCheckNow = onCheckNow
        self.onQuit = onQuit
    }

    func dismiss() {
        isVisible = false
        dismissCount += 1
    }
}

@Suite("Menu bar commands")
@MainActor
struct MenuTests {
    @Test("status bar menu exposes only Restart and Quit items")
    func menuHasOnlyRestartAndQuit() throws {
        let transport = RecordingMenuRPCTransport()
        let delegate = AppDelegate(
            transport: transport,
            permissionChecker: RecordingPermissionChecker(trusted: true),
            permissionGuide: RecordingPermissionGuide()
        )
        let menu = delegate.makeMenu()

        #expect(menu.items.map(\.title) == ["重启", "退出"])
        let restart = try #require(menu.items.first { $0.title == "重启" })
        let quit = try #require(menu.items.first { $0.title == "退出" })
        #expect(restart.action != nil)
        #expect(quit.action != nil)
    }

    @Test("trusted launch skips the permission guide and starts spool immediately")
    func trustedLaunchStartsDaemonDirectly() {
        let transport = RecordingMenuRPCTransport(running: false)
        let lifecycle = RecordingDaemonLifecycle()
        lifecycle.onLaunch = { transport.running = true }
        let permissions = RecordingPermissionChecker(trusted: true)
        let guide = RecordingPermissionGuide()

        let delegate = AppDelegate(
            transport: transport,
            lifecycleController: lifecycle,
            permissionChecker: permissions,
            permissionGuide: guide
        )

        #expect(delegate.checkPermissionAndStart(prompt: true))
        #expect(permissions.promptHistory == [true])
        #expect(guide.showCount == 0)
        #expect(!guide.isVisible)
        #expect(lifecycle.launchCount == 1)
        #expect(delegate.isDaemonRunningForTesting)
        #expect(transport.requests.map(\.method) == [RPCMethod.status.rawValue])
    }

    @Test("untrusted launch prompts, opens the guide window, and defers spool startup")
    func untrustedLaunchShowsGuideWithoutStartingDaemon() {
        let transport = RecordingMenuRPCTransport(running: false)
        let lifecycle = RecordingDaemonLifecycle()
        let permissions = RecordingPermissionChecker(trusted: false)
        let guide = RecordingPermissionGuide()

        let delegate = AppDelegate(
            transport: transport,
            lifecycleController: lifecycle,
            permissionChecker: permissions,
            permissionGuide: guide
        )

        #expect(!delegate.checkPermissionAndStart(prompt: true))
        #expect(permissions.promptHistory == [true])
        #expect(guide.showCount == 1)
        #expect(guide.isVisible)
        #expect(lifecycle.launchCount == 0)
        #expect(!delegate.isDaemonRunningForTesting)
    }

    @Test("guide window opens System Settings and auto-starts spool once permission is granted")
    func permissionGuideOpensSettingsAndStartsOnGrant() throws {
        let transport = RecordingMenuRPCTransport(running: false)
        let lifecycle = RecordingDaemonLifecycle()
        lifecycle.onLaunch = { transport.running = true }
        let permissions = RecordingPermissionChecker(trusted: false)
        let guide = RecordingPermissionGuide()

        let delegate = AppDelegate(
            transport: transport,
            lifecycleController: lifecycle,
            permissionChecker: permissions,
            permissionGuide: guide
        )

        #expect(!delegate.checkPermissionAndStart(prompt: true))
        let openSettings = try #require(guide.onOpenSettings)
        let checkNow = try #require(guide.onCheckNow)

        openSettings()
        #expect(permissions.openSettingsCount == 1)
        #expect(!checkNow())
        #expect(lifecycle.launchCount == 0)

        permissions.trusted = true
        #expect(checkNow())
        #expect(lifecycle.launchCount == 1)
        #expect(delegate.isDaemonRunningForTesting)
    }

    @Test("Restart quits the running daemon over IPC with 30s timeout and launches a fresh one")
    func restartQuitsAndRelaunchesDaemon() {
        let transport = RecordingMenuRPCTransport(running: true)
        transport.onQuit = { transport.running = false }
        let lifecycle = RecordingDaemonLifecycle()
        lifecycle.onLaunch = { transport.running = true }
        let permissions = RecordingPermissionChecker(trusted: true)
        let guide = RecordingPermissionGuide()

        let delegate = AppDelegate(
            transport: transport,
            lifecycleController: lifecycle,
            permissionChecker: permissions,
            permissionGuide: guide
        )
        let menu = delegate.makeMenu()
        performMenuItem("重启", in: menu)

        #expect(transport.requests.map(\.method) == [
            RPCMethod.quit.rawValue,
            RPCMethod.status.rawValue,
        ])
        #expect(transport.timeouts == [30, 3])
        #expect(lifecycle.forgetCount == 1)
        #expect(lifecycle.launchCount == 1)
        #expect(delegate.isDaemonRunningForTesting)
    }

    @Test("Restart without Accessibility permission shows the guide instead of launching")
    func restartWithoutPermissionShowsGuide() {
        let transport = RecordingMenuRPCTransport(running: false)
        let lifecycle = RecordingDaemonLifecycle()
        let permissions = RecordingPermissionChecker(trusted: false)
        let guide = RecordingPermissionGuide()

        let delegate = AppDelegate(
            transport: transport,
            lifecycleController: lifecycle,
            permissionChecker: permissions,
            permissionGuide: guide
        )
        let menu = delegate.makeMenu()
        performMenuItem("重启", in: menu)

        #expect(guide.showCount == 1)
        #expect(guide.isVisible)
        #expect(lifecycle.launchCount == 0)
    }

    @Test("App exit quits only the daemon this App launched, through IPC")
    func appExitUsesIPCOnlyForOwnedDaemon() {
        let ownedTransport = RecordingMenuRPCTransport(running: false)
        let lifecycle = RecordingDaemonLifecycle()
        lifecycle.onLaunch = { ownedTransport.running = true }
        let owned = AppDelegate(
            transport: ownedTransport,
            lifecycleController: lifecycle,
            permissionChecker: RecordingPermissionChecker(trusted: true),
            permissionGuide: RecordingPermissionGuide()
        )
        #expect(owned.checkPermissionAndStart(prompt: true))

        #expect(owned.applicationShouldTerminate(NSApplication.shared) == .terminateNow)
        #expect(ownedTransport.requests.map(\.method) == [
            RPCMethod.status.rawValue,
            RPCMethod.quit.rawValue,
        ])
        #expect(ownedTransport.timeouts == [3, 30])

        let externalTransport = RecordingMenuRPCTransport(running: true)
        let external = AppDelegate(
            transport: externalTransport,
            lifecycleController: RecordingDaemonLifecycle(),
            permissionChecker: RecordingPermissionChecker(trusted: true),
            permissionGuide: RecordingPermissionGuide()
        )
        #expect(external.checkPermissionAndStart(prompt: true))
        externalTransport.requests.removeAll()

        #expect(external.applicationShouldTerminate(NSApplication.shared) == .terminateNow)
        #expect(externalTransport.requests.isEmpty)
    }

    @Test("Stage Manager pause is tracked from status IPC")
    func stageManagerPauseUpdatesStateFromIPC() {
        let transport = RecordingMenuRPCTransport(running: true)
        transport.statusData = .object([
            "tilingEnabled": .bool(true),
            "effectiveTilingEnabled": .bool(false),
            "pauseReason": "stageManager",
        ])
        let delegate = AppDelegate(
            transport: transport,
            permissionChecker: RecordingPermissionChecker(trusted: true),
            permissionGuide: RecordingPermissionGuide()
        )

        #expect(delegate.checkPermissionAndStart(prompt: true))
        #expect(delegate.pauseReasonForTesting == .stageManager)

        transport.statusData = .object([
            "tilingEnabled": .bool(true),
            "effectiveTilingEnabled": .bool(true),
            "pauseReason": "none",
        ])
        #expect(delegate.checkPermissionAndStart(prompt: true))
        #expect(delegate.pauseReasonForTesting == nil)
    }

    @Test("background status failures stop a stale running state")
    func backgroundStatusFailureMarksDaemonNotRunning() async throws {
        let transport = RecordingMenuRPCTransport(running: true)
        let delegate = AppDelegate(
            transport: transport,
            permissionChecker: RecordingPermissionChecker(trusted: true),
            permissionGuide: RecordingPermissionGuide()
        )
        #expect(delegate.checkPermissionAndStart(prompt: true))
        #expect(delegate.isDaemonRunningForTesting)

        delegate.refreshStatusInBackgroundForTesting(
            socketPath: "/tmp/spool-missing-\(UUID().uuidString).sock"
        )
        try await Task.sleep(for: .milliseconds(100))

        #expect(!delegate.isDaemonRunningForTesting)
    }

    private func performMenuItem(_ title: String, in menu: NSMenu) {
        guard let item = menu.items.first(where: { $0.title == title }) else {
            Issue.record("missing menu item: \(title)")
            return
        }
        NSApplication.shared.sendAction(item.action!, to: item.target, from: item)
    }
}
