import AppKit
import SpoolIPCClient

/// 菜单栏应用实际发出的 RPC 请求。抽成 port 后，测试不必启动 daemon 或套接字，
/// 仍能断言点击菜单项或生命周期切换时发出的命令。
@MainActor
protocol MenuRPCTransport {
    func isDaemonRunning() -> Bool
    func send(_ request: RPCRequest, timeoutSeconds: Int) throws -> RPCResponse
}

@MainActor
private struct LiveMenuRPCTransport: MenuRPCTransport {
    func isDaemonRunning() -> Bool {
        SpoolIPCClient.isDaemonRunning()
    }

    func send(_ request: RPCRequest, timeoutSeconds: Int) throws -> RPCResponse {
        try SpoolIPCClient.send(request: request, timeoutSeconds: timeoutSeconds)
    }
}

/// Owns the one daemon process this App launched. Tests replace this controller
/// so menu behavior can be observed without spawning a real child process.
@MainActor
protocol DaemonLifecycleController: AnyObject {
    func launch() throws
    func isOwnedDaemonRunning() -> Bool
    func forgetExitedProcess()
}

@MainActor
private final class LiveDaemonLifecycleController: DaemonLifecycleController {
    private var daemonProcess: Process?

    func launch() throws {
        if daemonProcess?.isRunning == true { return }
        guard let executableURL = daemonExecutableURL() else {
            throw POSIXError(.ENOENT)
        }

        let process = Process()
        process.executableURL = executableURL
        process.arguments = ["run"]
        process.standardOutput = FileHandle.nullDevice
        process.standardError = FileHandle.nullDevice
        try process.run()
        daemonProcess = process
    }

    func forgetExitedProcess() {
        daemonProcess = nil
    }

    func isOwnedDaemonRunning() -> Bool {
        daemonProcess?.isRunning == true
    }

    /// 找 `spool` 可执行文件，优先使用当前 `.app` 内置（或同目录 staging）的 `spool`，
    /// 再回落到 bundle 同级目录与 `/usr/local/bin`、`/opt/homebrew/bin`。
    private func daemonExecutableURL() -> URL? {
        let fileManager = FileManager.default
        func executableFile(at url: URL) -> Bool {
            var isDirectory: ObjCBool = false
            return fileManager.fileExists(atPath: url.path, isDirectory: &isDirectory)
                && !isDirectory.boolValue
                && fileManager.isExecutableFile(atPath: url.path)
        }

        if let executableURL = Bundle.main.executableURL {
            let sibling = executableURL.deletingLastPathComponent().appendingPathComponent("spool")
            if executableFile(at: sibling) {
                return sibling
            }
        }

        let besideBundle = Bundle.main.bundleURL.deletingLastPathComponent().appendingPathComponent("spool")
        if executableFile(at: besideBundle) {
            return besideBundle
        }

        for candidate in ["/usr/local/bin/spool", "/opt/homebrew/bin/spool"] {
            let url = URL(fileURLWithPath: candidate)
            if executableFile(at: url) {
                return url
            }
        }
        let alert = NSAlert()
        alert.messageText = "未找到 spool 可执行文件"
        alert.informativeText = """
            SpoolApp 需要 `spool` 来启动后台服务，但以下位置都没有它：
            • \(besideBundle.path)
            • \(Bundle.main.executableURL?.deletingLastPathComponent().appendingPathComponent("spool").path ?? "(未知)")
            • /usr/local/bin/spool
            • /opt/homebrew/bin/spool

            请先执行 `./scripts/build`，或把 Rust `spool` 装到上面任一路径后重试。
            """
        alert.addButton(withTitle: "好")
        alert.runModal()
        return nil
    }
}

/// SpoolApp 的菜单栏代理。
///
/// 启动时先检查 macOS 辅助功能权限：
/// - 已有权限：直接拉起或附着到 `spool run` daemon，仅在菜单栏显示图标（菜单项：重启、退出）；
/// - 缺少权限：弹出系统授权提示并展示引导窗口，每秒轮询权限状态，授权后自动关闭窗口并启动 `spool`。
@MainActor
public final class AppDelegate: NSObject, NSApplicationDelegate {

    private var statusItem: NSStatusItem?

    /// daemon 是否在跑，只由"连得上套接字与否"决定，不缓存成配置。
    private var daemonRunning = false
    /// 只有这个 App 拉起的 daemon 才随 App 退出；外部 daemon 不归 App 所有。
    private var ownsDaemon = false
    private var hasAccessibilityPermission = false

    private var userTilingEnabled = false
    private var effectiveTilingEnabled = false
    private var pauseReason: StageManagerPauseReason?
    private var statusRefreshTimer: Timer?
    private var statusRefreshInFlight = false

    private let transport: any MenuRPCTransport
    private let lifecycleController: any DaemonLifecycleController
    private let permissionChecker: any AccessibilityPermissionChecking
    private let permissionGuide: any PermissionGuidePresenting

    public override convenience init() {
        self.init(
            transport: LiveMenuRPCTransport(),
            lifecycleController: LiveDaemonLifecycleController(),
            permissionChecker: LiveAccessibilityPermissionChecker(),
            permissionGuide: LivePermissionGuidePresenter()
        )
    }

    init(
        transport: any MenuRPCTransport,
        lifecycleController: any DaemonLifecycleController = LiveDaemonLifecycleController(),
        permissionChecker: any AccessibilityPermissionChecking = LiveAccessibilityPermissionChecker(),
        permissionGuide: any PermissionGuidePresenting = LivePermissionGuidePresenter()
    ) {
        self.transport = transport
        self.lifecycleController = lifecycleController
        self.permissionChecker = permissionChecker
        self.permissionGuide = permissionGuide
        super.init()
    }

    public func applicationDidFinishLaunching(_ notification: Notification) {
        NSApp.setActivationPolicy(.accessory)

        setupStatusItem()
        checkPermissionAndStart(prompt: true)

        #if DEBUG
        beginE2EAutomationIfRequested()
        #endif
    }

    public func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        permissionGuide.dismiss()
        // 退出 App 仍必须通过同一 Local IPC `.quit` seam，由 daemon 完成窗口复原。
        // 外部启动的 daemon 不归这个 App 所有，退出菜单栏时保持运行。
        if ownsDaemon && daemonRunning {
            _ = send(.quit)
        }
        ownsDaemon = false
        return .terminateNow
    }

    public func applicationWillTerminate(_ notification: Notification) {
        statusRefreshTimer?.invalidate()
        statusRefreshTimer = nil
        permissionGuide.dismiss()
    }

    // MARK: - 权限检查与引导

    /// 启动或重检辅助功能权限。暴露给测试直接验证授权/未授权分支。
    @discardableResult
    func checkPermissionAndStart(prompt: Bool) -> Bool {
        let trusted = permissionChecker.isTrusted(prompt: prompt)
        hasAccessibilityPermission = trusted
        if trusted {
            permissionGuide.dismiss()
            startOrAttachDaemon()
        } else {
            presentPermissionGuide()
            applyStatusPresentation()
        }
        return trusted
    }

    private func presentPermissionGuide() {
        permissionGuide.show(
            onOpenSettings: { [weak self] in
                self?.permissionChecker.openAccessibilitySettings()
            },
            onCheckNow: { [weak self] in
                guard let self else { return false }
                let trusted = self.permissionChecker.isTrusted(prompt: false)
                self.hasAccessibilityPermission = trusted
                if trusted {
                    self.startOrAttachDaemon()
                } else {
                    self.applyStatusPresentation()
                }
                return trusted
            },
            onQuit: {
                NSApp.terminate(nil)
            }
        )
    }

    // MARK: - 与 daemon 通信

    @discardableResult
    private func send(_ method: RPCMethod, _ params: [String: String]? = nil) -> RPCResponse? {
        do {
            let request = RPCRequest(method: method.rawValue, params: params)
            if method == .quit {
                return try transport.send(request, timeoutSeconds: 30)
            }
            return try transport.send(request, timeoutSeconds: 3)
        } catch {
            daemonRunning = false
            updateStatusItem()
            return nil
        }
    }

    // MARK: - 拉起与重启 daemon

    private func startOrAttachDaemon() {
        daemonRunning = transport.isDaemonRunning()
        if !daemonRunning {
            launchDaemon()
        } else {
            updateStatusItem()
        }
    }

    private func launchDaemon() {
        guard !transport.isDaemonRunning() else {
            daemonRunning = true
            ownsDaemon = false
            updateStatusItem()
            return
        }

        do {
            try lifecycleController.launch()
        } catch {
            print("⚠️ 无法启动 spool daemon: \(error)")
            daemonRunning = false
            ownsDaemon = false
            updateStatusItem()
            return
        }

        pollForDaemon()
    }

    private func pollForDaemon(attemptsRemaining: Int = 20) {
        if transport.isDaemonRunning() {
            daemonRunning = true
            ownsDaemon = lifecycleController.isOwnedDaemonRunning()
            updateStatusItem()
            return
        }
        guard attemptsRemaining > 0 else {
            daemonRunning = false
            ownsDaemon = false
            updateStatusItem()
            return
        }
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.1) { [weak self] in
            self?.pollForDaemon(attemptsRemaining: attemptsRemaining - 1)
        }
    }

    private func pollUntilStoppedThenLaunch(attemptsRemaining: Int = 30) {
        if !transport.isDaemonRunning() {
            launchDaemon()
            return
        }
        guard attemptsRemaining > 0 else {
            launchDaemon()
            return
        }
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.1) { [weak self] in
            self?.pollUntilStoppedThenLaunch(attemptsRemaining: attemptsRemaining - 1)
        }
    }

    // MARK: - 状态栏

    private func updateStatusItem() {
        if daemonRunning {
            refreshDaemonState()
        } else {
            userTilingEnabled = false
            effectiveTilingEnabled = false
            pauseReason = nil
        }
        applyStatusPresentation()
        updateStatusRefreshTimer()
    }

    private func applyStatusPresentation() {
        guard let button = statusItem?.button else { return }
        if let symbol = NSImage(
            systemSymbolName: "rectangle.split.2x2",
            accessibilityDescription: "Spool"
        ) {
            symbol.isTemplate = true
            button.image = symbol
            button.title = ""
        } else {
            button.title = "Spool"
        }

        let stageManagerPaused = daemonRunning && pauseReason == .stageManager
        button.toolTip = if !hasAccessibilityPermission {
            "Spool - 等待辅助功能权限"
        } else if !daemonRunning {
            "Spool - 未运行"
        } else if stageManagerPaused {
            "Spool - Stage Manager 已开启，平铺已暂停"
        } else {
            "Spool - 正在运行"
        }
    }

    private func refreshDaemonState() {
        guard daemonRunning else { return }
        guard let response = send(.status), response.success, let data = response.data else {
            return
        }
        applyDaemonStatus(data)
    }

    private func updateStatusRefreshTimer() {
        guard daemonRunning else {
            statusRefreshTimer?.invalidate()
            statusRefreshTimer = nil
            return
        }
        guard statusRefreshTimer == nil else { return }
        let timer = Timer(timeInterval: 1.0, repeats: true) { [weak self] _ in
            MainActor.assumeIsolated {
                guard let self, self.daemonRunning else { return }
                self.scheduleBackgroundStatusRefresh()
            }
        }
        RunLoop.main.add(timer, forMode: .common)
        statusRefreshTimer = timer
    }

    /// Periodic refresh must never sit on AppKit's main thread for the IPC
    /// timeout. The blocking socket read runs off-main; only applying the DTO
    /// returns to MainActor.
    func refreshStatusInBackgroundForTesting(socketPath: String) {
        scheduleBackgroundStatusRefresh(socketPath: socketPath)
    }

    var isDaemonRunningForTesting: Bool {
        daemonRunning
    }

    var pauseReasonForTesting: StageManagerPauseReason? {
        pauseReason
    }

    private func scheduleBackgroundStatusRefresh(
        socketPath: String = defaultSpoolSocketPath
    ) {
        guard daemonRunning, !statusRefreshInFlight else { return }
        statusRefreshInFlight = true
        let request = RPCRequest(method: RPCMethod.status.rawValue)
        DispatchQueue.global(qos: .utility).async { [weak self] in
            let response = try? SpoolIPCClient.send(
                request: request,
                socketPath: socketPath,
                timeoutSeconds: 3
            )
            DispatchQueue.main.async {
                guard let self else { return }
                self.statusRefreshInFlight = false
                guard let response else {
                    self.daemonRunning = false
                    self.updateStatusItem()
                    return
                }
                if response.success, let data = response.data {
                    self.applyDaemonStatus(data)
                    self.applyStatusPresentation()
                }
            }
        }
    }

    private func applyDaemonStatus(_ data: RPCValue) {
        userTilingEnabled = data["tilingEnabled"]?.boolValue == true
        effectiveTilingEnabled = data["effectiveTilingEnabled"]?.boolValue ?? userTilingEnabled
        pauseReason = data["pauseReason"]?.stringValue.flatMap(StageManagerPauseReason.init(rawValue:))
    }

    private func setupStatusItem() {
        let item = NSStatusBar.system.statusItem(withLength: NSStatusItem.squareLength)
        item.menu = makeMenu()
        self.statusItem = item
        applyStatusPresentation()
    }

    /// 正常运行时状态栏图标点击后只显示「重启」与「退出」两个菜单项。
    @discardableResult
    func makeMenu() -> NSMenu {
        let menu = NSMenu(title: "Spool")

        let restartItem = NSMenuItem(title: "重启", action: #selector(restartDaemon), keyEquivalent: "r")
        restartItem.target = self
        menu.addItem(restartItem)

        let quitItem = NSMenuItem(title: "退出", action: #selector(quitApp), keyEquivalent: "q")
        quitItem.target = self
        menu.addItem(quitItem)

        return menu
    }

    // MARK: - 菜单动作

    @objc private func restartDaemon() {
        guard permissionChecker.isTrusted(prompt: false) else {
            hasAccessibilityPermission = false
            presentPermissionGuide()
            applyStatusPresentation()
            return
        }
        hasAccessibilityPermission = true
        permissionGuide.dismiss()

        if transport.isDaemonRunning() {
            _ = send(.quit)
            daemonRunning = false
            ownsDaemon = false
            lifecycleController.forgetExitedProcess()
            updateStatusItem()
            pollUntilStoppedThenLaunch()
        } else {
            lifecycleController.forgetExitedProcess()
            launchDaemon()
        }
    }

    @objc private func quitApp() {
        NSApp.terminate(nil)
    }

    #if DEBUG
    // MARK: - Deterministic App/menu E2E automation

    private enum E2EAutomationStep {
        case waitForDaemon(Bool)
        case delay(TimeInterval)
        case menu(String)
        case rpc(RPCMethod, [String: String]?)
        case recordState
        case terminate
    }

    /// Debug-only App automation used by `scripts/test-e2e`. It drives real
    /// NSMenu actions and the production `SpoolIPCClient` against a staged UDS,
    /// but is inert unless the E2E environment explicitly opts in.
    private func beginE2EAutomationIfRequested() {
        guard
            let scenario = ProcessInfo.processInfo.environment["SPOOL_E2E_APP_SCENARIO"],
            let reportPath = ProcessInfo.processInfo.environment["SPOOL_E2E_APP_REPORT"]
        else { return }

        let steps: [E2EAutomationStep]
        switch scenario {
        case "menu-all":
            steps = [
                .waitForDaemon(true),
                .delay(0.3),
                .rpc(.reconcile, nil),
                .rpc(.toggle, nil),
                .rpc(.reconcile, nil),
                .rpc(.toggle, nil),
                .rpc(.moveWindow, ["direction": "right"]),
                .rpc(.resizeWindow, ["direction": "left"]),
                .rpc(.swap, ["containerA": "t:1", "containerB": "t:2"]),
                .rpc(.layout, ["operation": "swap", "direction": "left"]),
                .rpc(.layout, ["operation": "insert", "edge": "last"]),
                .rpc(.focus, ["direction": "left"]),
                .rpc(.rescue, nil),
                .rpc(.status, nil),
                .menu("重启"),
                .waitForDaemon(true),
                .delay(0.3),
                .recordState,
                .menu("退出"),
            ]
        case "status-timeout":
            steps = [
                .waitForDaemon(true),
                .delay(0.8),
                .rpc(.reconcile, nil),
                .delay(0.5),
                .recordState,
                .terminate,
            ]
        case "stage-manager-status":
            steps = [
                .waitForDaemon(true),
                .delay(0.4),
                .recordState,
                .delay(1.3),
                .recordState,
                .terminate,
            ]
        case "app-exit":
            steps = [
                .waitForDaemon(true),
                .recordState,
                .terminate,
            ]
        default:
            return
        }

        let reportURL = URL(fileURLWithPath: reportPath)
        DispatchQueue.main.async { [weak self] in
            self?.runE2EAutomation(steps, index: 0, reportURL: reportURL)
        }
    }

    private func runE2EAutomation(
        _ steps: [E2EAutomationStep],
        index: Int,
        reportURL: URL
    ) {
        guard index < steps.count else {
            writeE2EReport(["event": "finish"], to: reportURL)
            return
        }

        let next = { [weak self] in
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.08) {
                self?.runE2EAutomation(steps, index: index + 1, reportURL: reportURL)
            }
        }

        switch steps[index] {
        case .waitForDaemon(let expected):
            waitForE2EDaemonState(expected, attemptsRemaining: 200) { [weak self] reached in
                self?.writeE2EReport(
                    ["event": "daemon-state", "running": expected, "reached": reached],
                    to: reportURL
                )
                next()
            }
        case .delay(let seconds):
            DispatchQueue.main.asyncAfter(deadline: .now() + seconds) { next() }
        case .menu(let title):
            writeE2EReport(
                ["event": "menu-action", "title": title],
                to: reportURL
            )
            activateE2EMenuItem(title)
            next()
        case .rpc(let method, let params):
            let response = send(method, params)
            var entry: [String: Any] = ["event": "rpc", "method": method.rawValue]
            if let response {
                entry["response"] = e2eJSONObject(response)
            } else {
                entry["transportFailure"] = true
            }
            writeE2EReport(entry, to: reportURL)
            next()
        case .recordState:
            var state: [String: Any] = [
                "event": "record-state",
                "daemonRunning": daemonRunning,
                "hasAccessibilityPermission": hasAccessibilityPermission,
                "userTilingEnabled": userTilingEnabled,
                "effectiveTilingEnabled": effectiveTilingEnabled,
            ]
            if let pauseReason {
                state["pauseReason"] = pauseReason.rawValue
            }
            writeE2EReport(state, to: reportURL)
            next()
        case .terminate:
            NSApp.terminate(nil)
        }
    }

    private func waitForE2EDaemonState(
        _ expected: Bool,
        attemptsRemaining: Int,
        completion: @escaping (Bool) -> Void
    ) {
        if transport.isDaemonRunning() == expected {
            completion(true)
            return
        }
        guard attemptsRemaining > 0 else {
            completion(false)
            return
        }
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.1) { [weak self] in
            self?.waitForE2EDaemonState(
                expected,
                attemptsRemaining: attemptsRemaining - 1,
                completion: completion
            )
        }
    }

    private func activateE2EMenuItem(_ title: String) {
        guard
            let menu = statusItem?.menu,
            let item = menu.items.first(where: { $0.title == title }),
            let action = item.action,
            let target = item.target as? NSObject
        else {
            return
        }
        NSApplication.shared.sendAction(action, to: target, from: item)
    }

    private func e2eJSONObject<T: Encodable>(_ value: T) -> Any {
        guard
            let data = try? JSONEncoder().encode(value),
            let object = try? JSONSerialization.jsonObject(with: data)
        else {
            return ["encoding": "failed"]
        }
        return object
    }

    private func writeE2EReport(_ entry: [String: Any], to url: URL) {
        guard
            let data = try? JSONSerialization.data(
                withJSONObject: entry,
                options: [.sortedKeys]
            )
        else { return }
        if !FileManager.default.fileExists(atPath: url.path) {
            FileManager.default.createFile(atPath: url.path, contents: nil)
        }
        guard let handle = try? FileHandle(forWritingTo: url) else { return }
        defer { try? handle.close() }
        do {
            try handle.seekToEnd()
            try handle.write(contentsOf: data + Data([0x0A]))
        } catch {
            return
        }
    }
    #endif
}

enum StageManagerPauseReason: String {
    case stageManager
}
