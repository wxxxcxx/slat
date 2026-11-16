import AppKit
import SpoolIPC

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
        IPCClient.isDaemonRunning()
    }

    func send(_ request: RPCRequest, timeoutSeconds: Int) throws -> RPCResponse {
        try IPCClient.send(request: request, timeoutSeconds: timeoutSeconds)
    }
}

/// Owns the one daemon process this App launched. Tests replace this controller
/// so menu behavior can be observed without spawning a real child process.
@MainActor
protocol DaemonLifecycleController: AnyObject {
    func launch() throws
    func terminate()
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

    func terminate() {
        if let process = daemonProcess, process.isRunning {
            process.terminate()
        }
        daemonProcess = nil
    }

    func forgetExitedProcess() {
        daemonProcess = nil
    }

    /// 找 `spool` 可执行文件，按三级回落。
    ///
    /// 三级都写全，是因为三种安装方式并存：打包成 `.app` 时 `spool` 与 bundle 并排；
    /// `swift build` 后两个可执行文件都在 `.build/debug/`；用户也可能手工装到了 PATH 里。
    /// 只认其中一种，剩下两种场景的用户会看到"菜单点了没反应"。
    private func daemonExecutableURL() -> URL? {
        let fileManager = FileManager.default

        let besideBundle = Bundle.main.bundleURL.deletingLastPathComponent().appendingPathComponent("spool")
        if fileManager.isExecutableFile(atPath: besideBundle.path) {
            return besideBundle
        }

        if let executableURL = Bundle.main.executableURL {
            let sibling = executableURL.deletingLastPathComponent().appendingPathComponent("spool")
            if fileManager.isExecutableFile(atPath: sibling.path) {
                return sibling
            }
        }

        for candidate in ["/usr/local/bin/spool", "/opt/homebrew/bin/spool"] {
            if fileManager.isExecutableFile(atPath: candidate) {
                return URL(fileURLWithPath: candidate)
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

            请先执行 `swift build`，或把 `spool` 装到上面任一路径后重试。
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

    private weak var daemonStatusItem: NSMenuItem?
    private weak var enableTilingItem: NSMenuItem?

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
    }

    public func applicationWillTerminate(_ notification: Notification) {
        // 只处理自己拉起的那个子进程：用户主动 `spool run` 起的 daemon 不该被菜单栏应用
        // 的退出顺手杀掉，否则关掉图标就等于丢掉了平铺。
        lifecycleController.terminate()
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
            updateStatusItem()
            return
        }
        guard attemptsRemaining > 0 else {
            daemonRunning = false
            updateStatusItem()
            return
        }
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.1) { [weak self] in
            self?.pollForDaemon(attemptsRemaining: attemptsRemaining - 1)
        }
    }

    // MARK: - 状态栏

    /// 图标与文案反映 daemon 在不在跑，并顺带同步 `Enable Tiling` 的勾选状态。
    private func updateStatusItem() {
        daemonStatusItem?.title = daemonRunning ? "Daemon: running" : "Daemon: not running"

        if daemonRunning {
            refreshTilingState()
        } else {
            enableTilingItem?.state = .off
        }

        guard let button = statusItem?.button else { return }
        button.title = daemonRunning ? "🪟" : "⚪️"
        button.toolTip = daemonRunning
            ? "Spool - daemon 正在运行"
            : "Spool - daemon 未运行（用 Start Daemon 启动）"
    }

    /// 勾选状态只从 `status` 的 `tilingEnabled` 读：那是引擎的真实状态，
    /// 不是上一次 toggle 的返回值，也不是本应用自己记的账。
    private func refreshTilingState() {
        guard daemonRunning else { return }
        let response = send(.status)
        enableTilingItem?.state = (response?.data?["tilingEnabled"]?.boolValue == true) ? .on : .off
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

        let rescueItem = NSMenuItem(title: "Rescue Offscreen Windows", action: #selector(rescueWindows), keyEquivalent: "")
        rescueItem.target = self
        menu.addItem(rescueItem)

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

    // MARK: - 菜单动作

    @objc private func toggleTiling(_ sender: NSMenuItem) {
        send(.toggle)
        refreshTilingState()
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

    @objc private func focusParent() {
        send(.focus, ["direction": "parent"])
    }

    @objc private func focusChild() {
        send(.focus, ["direction": "child"])
    }

    @objc private func focusFloatingWindow() {
        send(.focus, ["direction": "floating"])
    }

    @objc private func focusTilingWindow() {
        send(.focus, ["direction": "tiling"])
    }

    @objc private func toggleFloatingWindowAction() {
        send(.toggleFloating)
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
        // 应用和 daemon 一起退：留着无人使用的 daemon 只会让下一次启动撞上"已被占用"。
        send(.quit)
        NSApp.terminate(nil)
    }
}
