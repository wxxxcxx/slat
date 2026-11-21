import AppKit
import SpoolIPCClient

/// 菜单栏应用实际发出的 RPC 请求。抽成 port 后，测试不必启动 daemon 或套接字，
/// 仍能断言点击某个菜单项时发出的命令。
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

    /// 找 `spool` 可执行文件，按三级回落。
    ///
    /// 三级都写全，是因为打包、`./scripts/build` staging 与手工安装三种场景并存。
    /// 只认其中一种，剩下场景的用户会看到"菜单点了没反应"。
    private func daemonExecutableURL() -> URL? {
        let fileManager = FileManager.default
        func executableFile(at url: URL) -> Bool {
            var isDirectory: ObjCBool = false
            return fileManager.fileExists(atPath: url.path, isDirectory: &isDirectory)
                && !isDirectory.boolValue
                && fileManager.isExecutableFile(atPath: url.path)
        }

        let besideBundle = Bundle.main.bundleURL.deletingLastPathComponent().appendingPathComponent("spool")
        if executableFile(at: besideBundle) {
            return besideBundle
        }

        if let executableURL = Bundle.main.executableURL {
            let sibling = executableURL.deletingLastPathComponent().appendingPathComponent("spool")
            if executableFile(at: sibling) {
                return sibling
            }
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
            菜单栏应用需要 `spool` 来启动 daemon，但以下位置都没有它：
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
/// 它只是 daemon 的通信客户端：不持有引擎、不装热键、不检查辅助功能权限。
/// 菜单里的每一项都翻译成一次 RPC 调用，交给 `spool run` 那个进程去执行。
/// 引擎只有一份，就住在 daemon 里；这里再起一份只会让两个进程抢同一批窗口。
@MainActor
public final class AppDelegate: NSObject, NSApplicationDelegate {

    private var statusItem: NSStatusItem?

    /// daemon 是否在跑，只由"连得上套接字与否"决定，不缓存成配置。
    private var daemonRunning = false
    /// 只有这个 App 拉起的 daemon 才随 App 退出；外部 daemon 不归 App 所有。
    private var ownsDaemon = false

    private weak var daemonStatusItem: NSMenuItem?
    private weak var enableTilingItem: NSMenuItem?
    private var layoutMenuItems: [NSMenuItem] = []
    private var userTilingEnabled = false
    private var effectiveTilingEnabled = false
    private var pauseReason: StageManagerPauseReason?
    private var statusRefreshTimer: Timer?
    private var statusRefreshInFlight = false

    private let transport: any MenuRPCTransport
    private let lifecycleController: any DaemonLifecycleController

    public override convenience init() {
        self.init(
            transport: LiveMenuRPCTransport(),
            lifecycleController: LiveDaemonLifecycleController()
        )
    }

    init(
        transport: any MenuRPCTransport,
        lifecycleController: any DaemonLifecycleController = LiveDaemonLifecycleController()
    ) {
        self.transport = transport
        self.lifecycleController = lifecycleController
        super.init()
    }

    public func applicationDidFinishLaunching(_ notification: Notification) {
        NSApp.setActivationPolicy(.accessory)

        print("🚀 SpoolApp started (menu bar client of the spool daemon)")

        // 1. 先看 daemon 是否已由别人（终端 / 登录项）拉起；连得上就什么都不用做。
        daemonRunning = transport.isDaemonRunning()

        // 2. 没在跑就尝试拉起；成功与否由 `pollForDaemon` 在随后的 2 秒内确认。
        if !daemonRunning {
            launchDaemon()
        }

        // 3. 菜单必须最后建：它的勾选状态和状态栏图标都读 `daemonRunning`。
        setupStatusItem()
        updateStatusItem()

        #if DEBUG
        beginE2EAutomationIfRequested()
        #endif
    }

    public func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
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
    }

    // MARK: - 与 daemon 通信

    /// 菜单动作的唯一出口：一次 RPC，失败就把 daemon 记成没在跑并刷新图标。
    ///
    /// 所有动作都走这里，所以"某个菜单项忘了处理连不上"这类不一致不可能出现。
    ///
    /// `quit` 要单独给一个更长的超时：daemon 在应答之前先把屏外窗口搬回屏幕，最坏是每窗口
    /// 3 次尝试 × 0.3s。用默认的 3 秒时窗口一多，菜单这边会先超时并把 daemon 记成"没在跑"，
    /// 而事实上它正在收尾——图标于是与服务状态相反。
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

    // MARK: - 拉起 daemon

    /// 尝试在当前机器上找到 `spool` 可执行文件并以后台子进程方式启动它。
    ///
    /// 已经在跑时直接返回：第二个 daemon 会撞上"已被占用"判定，起不来也白费一次进程创建。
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
            // 拉不起来就保持 `daemonRunning == false`：状态栏停在"没在跑"，用户看得见。
            print("⚠️ 无法启动 spool daemon: \(error)")
            return
        }

        pollForDaemon()
    }

    /// 拉起之后每 100 毫秒探测一次，最多 20 次（约 2 秒）。
    ///
    /// 递归 `asyncAfter` 而不是 `sleep`：主线程要能继续画菜单栏，等待 daemon 绑定套接字
    /// 不该冻结整个应用的界面。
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

    // MARK: - 状态栏

    /// 图标与文案反映 daemon 在不在跑，并顺带同步引擎的暂停事实。
    private func updateStatusItem() {
        if daemonRunning {
            refreshDaemonState()
        } else {
            enableTilingItem?.state = .off
            userTilingEnabled = false
            effectiveTilingEnabled = false
            pauseReason = nil
        }
        applyStatusPresentation()
        updateStatusRefreshTimer()
    }

    private func applyStatusPresentation() {
        let stageManagerPaused = daemonRunning && pauseReason == .stageManager
        daemonStatusItem?.title = if !daemonRunning {
            "Daemon: not running"
        } else if stageManagerPaused {
            "暂停（Stage Manager）"
        } else {
            "Daemon: running"
        }
        enableTilingItem?.state = userTilingEnabled ? .on : .off
        if daemonRunning {
            for item in layoutMenuItems {
                item.isEnabled = !stageManagerPaused
            }
        }

        guard let button = statusItem?.button else { return }
        button.title = if !daemonRunning {
            "⚪️"
        } else if stageManagerPaused {
            "⏸ 暂停（Stage Manager）"
        } else {
            "🪟"
        }
        button.toolTip = if !daemonRunning {
            "Spool - daemon 未运行（用 Start Daemon 启动）"
        } else if stageManagerPaused {
            "Spool - Stage Manager 已开启，平铺已暂停"
        } else {
            "Spool - daemon 正在运行"
        }
    }

    /// 状态只从 `status` IPC 读：用户意图和有效平铺状态分开，App 不自行推断
    /// Stage Manager 或缓存引擎状态。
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
        let item = NSStatusBar.system.statusItem(withLength: NSStatusItem.variableLength)
        item.menu = makeMenu()
        self.statusItem = item
    }

    /// 构建整个菜单但不装到状态栏上。测试可以直接触发菜单项并观察 RPC port。
    @discardableResult
    func makeMenu() -> NSMenu {
        let menu = NSMenu(title: "Spool")
        menu.autoenablesItems = false
        layoutMenuItems = []

        let headerItem = NSMenuItem(title: "Spool Window Manager", action: nil, keyEquivalent: "")
        headerItem.isEnabled = false
        menu.addItem(headerItem)

        let statusLine = NSMenuItem(title: "Daemon: not running", action: nil, keyEquivalent: "")
        statusLine.isEnabled = false
        menu.addItem(statusLine)
        daemonStatusItem = statusLine

        menu.addItem(NSMenuItem.separator())

        let toggleItem = NSMenuItem(title: "Enable Tiling", action: #selector(toggleTiling), keyEquivalent: "t")
        toggleItem.keyEquivalentModifierMask = [.option, .command]
        toggleItem.target = self
        menu.addItem(toggleItem)
        enableTilingItem = toggleItem

        // 这里必须请求 Manual Reconcile，而不是重建容器树：菜单键位保留 `⌥⌘R`，
        // 用户获得的修复能力变了，但不必重新学习快捷键。
        let reconcileItem = NSMenuItem(title: "Reconcile", action: #selector(reconcileDesktop), keyEquivalent: "r")
        reconcileItem.keyEquivalentModifierMask = [.option, .command]
        reconcileItem.target = self
        menu.addItem(reconcileItem)
        layoutMenuItems.append(reconcileItem)

        menu.addItem(NSMenuItem.separator())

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

        let previousItem = NSMenuItem(title: "Focus Previous", action: #selector(focusPrevious), keyEquivalent: "")
        previousItem.target = self
        navMenu.addItem(previousItem)

        let nextItem = NSMenuItem(title: "Focus Next", action: #selector(focusNext), keyEquivalent: "")
        nextItem.target = self
        navMenu.addItem(nextItem)

        let firstItem = NSMenuItem(title: "Focus First", action: #selector(focusFirst), keyEquivalent: "")
        firstItem.target = self
        navMenu.addItem(firstItem)

        let lastItem = NSMenuItem(title: "Focus Last", action: #selector(focusLast), keyEquivalent: "")
        lastItem.target = self
        navMenu.addItem(lastItem)

        navMenu.addItem(NSMenuItem.separator())

        let focusFloatItem = NSMenuItem(title: "Focus Floating Window", action: #selector(focusFloatingWindow), keyEquivalent: "f")
        focusFloatItem.keyEquivalentModifierMask = [.option, .command]
        focusFloatItem.target = self
        navMenu.addItem(focusFloatItem)

        let focusTileItem = NSMenuItem(title: "Focus Tiling Window", action: #selector(focusTilingWindow), keyEquivalent: "g")
        focusTileItem.keyEquivalentModifierMask = [.option, .command]
        focusTileItem.target = self
        navMenu.addItem(focusTileItem)

        for (title, action) in [
            ("Swap Focused Left", #selector(swapFocusedLeft)),
            ("Swap Focused Right", #selector(swapFocusedRight)),
            ("Swap Focused Up", #selector(swapFocusedUp)),
            ("Swap Focused Down", #selector(swapFocusedDown)),
            ("Move Focused to First Slot", #selector(moveFocusedToFirstSlot)),
            ("Move Focused to Last Slot", #selector(moveFocusedToLastSlot)),
        ] {
            let item = NSMenuItem(title: title, action: action, keyEquivalent: "")
            item.target = self
            navMenu.addItem(item)
        }

        let navSubmenuItem = NSMenuItem(title: "Window Chain", action: nil, keyEquivalent: "")
        navSubmenuItem.submenu = navMenu
        menu.addItem(navSubmenuItem)
        layoutMenuItems.append(navSubmenuItem)

        menu.addItem(NSMenuItem.separator())

        let rescueItem = NSMenuItem(title: "Rescue Offscreen Windows", action: #selector(rescueWindows), keyEquivalent: "")
        rescueItem.target = self
        menu.addItem(rescueItem)
        layoutMenuItems.append(rescueItem)

        menu.addItem(NSMenuItem.separator())

        // daemon 生命周期只有两个动作：起、停。文案不承诺"停了还能恢复原布局"，
        // 因为布局没有持久化，重开的 daemon 会按当时的活跃顺序重新排。
        let startItem = NSMenuItem(title: "Start Daemon", action: #selector(startDaemon), keyEquivalent: "")
        startItem.target = self
        menu.addItem(startItem)

        let stopItem = NSMenuItem(title: "Stop Daemon", action: #selector(stopDaemon), keyEquivalent: "")
        stopItem.target = self
        menu.addItem(stopItem)

        menu.addItem(NSMenuItem.separator())

        let quitItem = NSMenuItem(title: "Quit Spool", action: #selector(quitApp), keyEquivalent: "q")
        quitItem.target = self
        menu.addItem(quitItem)

        return menu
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
    /// NSMenu actions and the production `SpoolIPCClient` against a staged UDS, but
    /// is inert unless the E2E environment explicitly opts in.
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
                .menu("Reconcile"),
                .menu("Enable Tiling"),
                .menu("Reconcile"),
                .menu("Enable Tiling"),
                .rpc(.moveWindow, ["direction": "right"]),
                .rpc(.resizeWindow, ["direction": "left"]),
                .rpc(.swap, ["containerA": "t:1", "containerB": "t:2"]),
                .rpc(.layout, ["operation": "swap", "direction": "left"]),
                .rpc(.layout, ["operation": "insert", "edge": "last"]),
                .menu("Focus Left"),
                .menu("Focus Right"),
                .menu("Focus Up"),
                .menu("Focus Down"),
                .menu("Focus Previous"),
                .menu("Focus Next"),
                .menu("Focus First"),
                .menu("Focus Last"),
                .menu("Focus Floating Window"),
                .menu("Focus Tiling Window"),
                .menu("Swap Focused Left"),
                .menu("Swap Focused Right"),
                .menu("Swap Focused Up"),
                .menu("Swap Focused Down"),
                .menu("Move Focused to First Slot"),
                .menu("Move Focused to Last Slot"),
                .menu("Rescue Offscreen Windows"),
                .rpc(.status, nil),
                .menu("Stop Daemon"),
                .waitForDaemon(false),
                .menu("Start Daemon"),
                .waitForDaemon(true),
                .delay(0.3),
                .recordState,
                .menu("Quit Spool"),
            ]
        case "status-timeout":
            steps = [
                .waitForDaemon(true),
                .delay(0.8),
                .menu("Reconcile"),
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
                "menuStatus": daemonStatusItem?.title ?? "",
                "layoutEnabled": layoutMenuItems.allSatisfy(\.isEnabled),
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
            let item = findE2EMenuItem(title, in: menu),
            let action = item.action,
            let target = item.target as? NSObject
        else {
            return
        }
        NSApplication.shared.sendAction(action, to: target, from: item)
    }

    private func findE2EMenuItem(_ title: String, in menu: NSMenu) -> NSMenuItem? {
        for item in menu.items {
            if item.title == title { return item }
            if let submenu = item.submenu, let found = findE2EMenuItem(title, in: submenu) {
                return found
            }
        }
        return nil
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

    // MARK: - 菜单动作

    @objc private func toggleTiling(_ sender: NSMenuItem) {
        send(.toggle)
        updateStatusItem()
    }

    @objc private func reconcileDesktop() {
        send(.reconcile)
    }

    @objc private func focusLeft() {
        send(.focus, ["direction": "left"])
    }

    @objc private func focusRight() {
        send(.focus, ["direction": "right"])
    }

    @objc private func focusUp() {
        send(.focus, ["direction": "up"])
    }

    @objc private func focusDown() {
        send(.focus, ["direction": "down"])
    }

    @objc private func focusPrevious() {
        send(.focus, ["direction": "prev"])
    }

    @objc private func focusNext() {
        send(.focus, ["direction": "next"])
    }

    @objc private func focusFirst() {
        send(.focus, ["direction": "first"])
    }

    @objc private func focusLast() {
        send(.focus, ["direction": "last"])
    }

    @objc private func focusFloatingWindow() {
        send(.focus, ["direction": "floating"])
    }

    @objc private func focusTilingWindow() {
        send(.focus, ["direction": "tiling"])
    }

    @objc private func swapFocusedLeft() {
        send(.layout, ["operation": "swap", "direction": "left"])
    }

    @objc private func swapFocusedRight() {
        send(.layout, ["operation": "swap", "direction": "right"])
    }

    @objc private func swapFocusedUp() {
        send(.layout, ["operation": "swap", "direction": "up"])
    }

    @objc private func swapFocusedDown() {
        send(.layout, ["operation": "swap", "direction": "down"])
    }

    @objc private func moveFocusedToFirstSlot() {
        send(.layout, ["operation": "insert", "edge": "first"])
    }

    @objc private func moveFocusedToLastSlot() {
        send(.layout, ["operation": "insert", "edge": "last"])
    }

    @objc private func rescueWindows() {
        send(.rescue)
    }

    @objc private func startDaemon() {
        launchDaemon()
    }

    @objc private func stopDaemon() {
        guard send(.quit) != nil else { return }
        daemonRunning = false
        lifecycleController.forgetExitedProcess()
        updateStatusItem()
    }

    @objc private func quitApp() {
        NSApp.terminate(nil)
    }
}

private enum StageManagerPauseReason: String {
    case stageManager
}
