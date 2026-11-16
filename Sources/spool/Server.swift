import Foundation
import AppKit
import SpoolOS
import SpoolCore
import SpoolLuaConfig
import SpoolSettings
import SpoolIPC

/// Core runtime daemon for the Spool window manager (runs in the `spool` binary).
///
/// Features:
/// - Full TilingCoordinator managing ContainerTree, 4-state engine, and visual overlays.
/// - Local IPC server listening on Unix Domain Socket (`/tmp/spool.sock`).
/// - JSON-RPC request dispatcher handling CLI and App remote procedure calls.
public final class SpoolServer: @unchecked Sendable {
    public static let shared = SpoolServer()

    private var isRunning = false
    private var instanceLock: DaemonInstanceLock?
    private let ipcServer = IPCServer()
    public private(set) var coordinator: TilingCoordinator?

    /// The two signal sources, held here because a `DispatchSource` stops delivering as soon as the last
    /// reference to it dies. `setupSignalHandlers` used to keep them in local `let`s, so both sources were
    /// deallocated before `RunLoop.main.run()` and Ctrl+C / `kill` left the daemon alive with its windows
    /// still tiled — the same "the restore never runs" failure as `exit(0)` racing a `Task`.
    private var signalSources: [DispatchSourceSignal] = []
    private init() {}

    /// 复原只跑一次的结果：`quit` 的 RPC 分支先跑它拿到数字，`stop()` 复用它。
    ///
    /// 为什么必须只跑一次：复原最坏是每窗口 3 次尝试 × 0.3s，而且每个回不来的窗口都会报一条 `error`。
    /// 跑第二遍不会得到不同的答案，只会让退出多等一段、并在日志里把同一个失败记两遍——同一个窗口
    /// 报两条 error，读日志的人就分不清是一扇窗回不来还是两扇。
    ///
    /// 它同时是"复原必须在应答之前同步跑完"的落点：`stop()` 里的 `exit(0)` 会抢在异步任务前面，而
    /// 这段代码发生在 `handleRPCRequest` 返回之前——`IPCServer.handleClient` 是在 `onRPCRequest`
    /// 返回之后才 `write` 套接字的，所以应答送达时窗口已经真的搬完了。
    ///
    /// 复原本身会在主线程上阻塞（`Thread.sleep` 等动画），而对账定时器也挂在主队列上，所以两者不会
    /// 交错：不必先停节拍再复原。
    @MainActor private var restoreOutcome: Int?

    /// 退出前的复原，只跑一次。`nil` 表示"引擎从未起来过"，不是"零个没复原"。
    ///
    /// `coordinator == nil` 只出现在启动时权限没通过那条路径上（见 `start()`）：那种情况下本进程没有
    /// 停放过任何窗口，编一个 0 出来会把"没做事"说成"做完了"。这条路径今天还被 `handleRPCRequest`
    /// 开头那道 guard 挡在前面（引擎没起来时整条 RPC 返回失败），所以这里的 `nil` 分支是为"那道
    /// guard 以后放宽"留的：应答里少一个键是诚实，多一个 0 是撒谎，两个成本不对称。
    @MainActor
    private func unrestoredBeforeQuit() -> Int? {
        if let restoreOutcome { return restoreOutcome }
        guard let coordinator else { return nil }
        let count = coordinator.gracefulRestore()
        restoreOutcome = count
        return count
    }

    /// Starts the Spool window management service with Local IPC / RPC server.
    @discardableResult
    public func start() -> Bool {
        guard !isRunning else { return true }

        // 第一道保护由 Swift/Rust 变体共享：同一 socket 的 `.lock` 文件上做非阻塞 flock。
        // 即使两个实现同时越过 live-socket 探测，也只有一个能拿到所有权。
        do {
            instanceLock = try DaemonInstanceLock.acquire()
        } catch {
            print("⚠️ 已有 spool daemon 持有实例锁（\(defaultSpoolSocketPath).lock）：\(error)")
            return false
        }

        // 第二道保护：只有无人监听时才允许清掉残留 socket。
        if IPCClient.isDaemonRunning() {
            print("⚠️ 已有 spool daemon 在运行（\(defaultSpoolSocketPath)）；本进程不启动第二个引擎。")
            instanceLock?.release()
            instanceLock = nil
            return false
        }

        isRunning = true

        print("🚀 Starting \(SpoolVersion.buildName) Daemon...")
        print("Version: \(SpoolVersion.current)")

        // 1. Check Accessibility permissions
        if !SpoolOS.isAccessibilityAuthorized {
            print("⚠️ Accessibility permission is not granted!")
            print("   Requesting permission dialog...")
            SpoolOS.requestAccessibilityPermission()
            print("   Please grant Accessibility in System Settings -> Privacy & Security -> Accessibility, then re-launch.")
            isRunning = false
            instanceLock?.release()
            instanceLock = nil
            return false
        }
        print("✅ Accessibility permission verified.")

        // 2. Check Screen Capture permissions (optional)
        if SpoolOS.isScreenCaptureAuthorized {
            print("✅ Screen capture permission verified.")
        } else {
            print("ℹ️ Screen capture permission not granted (optional, needed for window previews/screenshots).")
        }

        // 3. Register system exit signal handlers (SIGINT, SIGTERM)
        setupSignalHandlers()

        // 4. Start Local IPC / RPC Unix Domain Socket Server. Failure is fatal for
        // this process: entering AppKit without a reachable socket would look alive
        // while every App probe reports not running.
        guard setupIPCServer() else {
            isRunning = false
            instanceLock?.release()
            instanceLock = nil
            return false
        }

        // 5. Initialize Core Tiling Coordinator on MainActor
        Task { @MainActor in
            // Read ~/.config/spool/config.json once at startup; no hot reload.
            let config = LayoutConfig.load()
            let coord = TilingCoordinator(config: config)
            self.coordinator = coord
            coord.start()
            print("🌲 Core TilingCoordinator initialized and running.")

            // 热键跟着引擎走：谁管理窗口，谁就拥有全局按键。菜单栏应用不再自己起引擎，
            // 所以它也不再需要 `GlobalHotkeyManager`，两处各装一份只会互相抢 CGEventTap。
            //
            // 单例留在 `SpoolCore` 而不是搬进本目标：`KeyBindingTests` 直接测
            // `GlobalHotkeyManager.shared`，而测试目标依赖不了可执行目标。
            GlobalHotkeyManager.shared.setBindings(config.keyBindings)
            GlobalHotkeyManager.shared.onAction = { action in
                SpoolServer.shared.performHotkeyAction(action)
            }
            GlobalHotkeyManager.shared.start()
        }

        print("📡 Local IPC Socket Server listening on \(ipcServer.socketPath)")
        print("✨ Spool Daemon is active. Ready for CLI and App interactions via Local IPC / RPC.")
        print("   Press Ctrl+C to terminate.")

        // 6. Enter main run loop
        //
        // 必须走 `NSApplication.run()`，不能只 `RunLoop.main.run()`：`NSEvent` 的全局监视器
        // （`leftMouseDown` / `leftMouseUp`）要等 AppKit 把事件端口挂到 run loop 上才会投递，而那只发生
        // 在 `NSApplication.run()` 里。只跑 `RunLoop.main.run()` 时监视器装得上、回调永远不来——08 号的
        // `cmd+alt` 拖动换位与 07 号的点击聚焦都会静默失效（真机上表现为"按下鼠标什么都没发生"）。
        //
        // `.accessory` 而不是 `.regular`：daemon 不该出现在 Dock 与 Cmd+Tab 里，它没有自己的窗口要给
        // 用户看。这个形态与"后台进程 + 菜单栏应用"的分工一致，也不改变 `spool` 作为命令行工具的身份。
        DaemonAppKitEventLoop.run()
        return true
    }

    /// Stops the server and gracefully restores windows and cleans up the socket.
    ///
    /// Every teardown step runs before `exit(0)`, on the thread that called this method. The restore in
    /// particular cannot be handed to a `Task {}`: `exit(0)` does not give the concurrency runtime a
    /// chance to run it, so the parked windows would stay offscreen forever (§5.5).
    ///
    /// Idempotent: the first caller runs the sequence and exits the process; a second caller can only
    /// arrive before that `exit(0)` returns, and it sees `isRunning == false` and returns immediately.
    public func stop() {
        guard isRunning else { return }
        print("\n🛑 Shutting down Spool Daemon...")
        isRunning = false

        // The coordinator is `@MainActor` and is created from the main run loop (`start()`), so every
        // caller of `stop()` is already on the main thread: the RPC path comes from
        // `handleRPCRequest` (wrapped in `DispatchQueue.main.sync`) and both signal sources use
        // `queue: .main`. `assumeIsolated` states that fact instead of hopping asynchronously, which is
        // what made `exit(0)` win the race.
        //
        // 复原的数字只有一份：`quit` 的 RPC 分支已经跑过复原就复用它（`restoreOutcome`），信号退出
        // 这条路径则让 `coordinator.stop()` 自己跑。第二次写窗口不会改变结论，只会多等一段、并为
        // 同一个窗口再报一条 error。
        let unrestored = MainActor.assumeIsolated { () -> Int? in
            // 先摘热键，再停引擎：反过来的话 `coordinator.stop()` 会把窗口还原，
            // 而这段时间里按下的和弦还会打到已经停掉的引擎上。
            GlobalHotkeyManager.shared.stop()
            guard let coordinator = self.coordinator else { return nil }
            return coordinator.stop(alreadyRestored: self.restoreOutcome)
        }

        // 这一个数字有两个出口，说的是同一件事：
        //
        // 1. `quit` 的 RPC 应答（见 `handleRPCRequest` 的 `quit` 分支）：用户在另一个终端敲
        //    `spool quit`，他只看得到那里。
        // 2. 下面这几行：`spool run` 那个终端里的记录。信号退出（Ctrl+C / kill）没有 RPC 应答，
        //    这条输出是唯一的出口。
        //
        // 两处都保留，因为它们服务的是两个不同的人：敲命令的人与看着 daemon 的人。
        // `nil` 只出现在引擎从未起来过的那条路径上（启动时权限没通过）：那种情况下本进程没有
        // 停放过任何窗口，说"都复原了"并不违背事实，但更容易误导，所以什么都不说。
        switch unrestored {
        case .some(0):
            print("✅ All parked windows restored to screen.")
        case .some(let count) where count > 0:
            print("⚠️ \(count) window(s) could not be moved back on screen.")
            print("   See `log show --predicate 'subsystem == \"com.spool\"'` for which ones and why.")
        default:
            break
        }

        ipcServer.stop()
        instanceLock?.release()
        instanceLock = nil
        exit(0)
    }

    // MARK: - Local IPC / RPC Server Setup

    private func setupIPCServer() -> Bool {
        ipcServer.onRPCRequest = { [weak self] request in
            DispatchQueue.main.sync {
                MainActor.assumeIsolated {
                    self?.handleRPCRequest(request) ?? RPCResponse.failure(id: request.id, message: "Server shutting down")
                }
            }
        }

        do {
            try ipcServer.start()
            return true
        } catch {
            print("⚠️ Failed to bind IPC socket at \(ipcServer.socketPath): \(error)")
            return false
        }
    }

    @MainActor
    private func handleRPCRequest(_ request: RPCRequest) -> RPCResponse {
        guard let coordinator = self.coordinator else {
            return RPCResponse.failure(id: request.id, message: "Coordinator not initialized")
        }

        // 先识别 wire method，再判断 daemon 当前能不能处理它。否则已删除的方法在 busy
        // 状态下会被误报成“稍后重试”，而不是稳定地得到 unknown method；客户端会把前者
        // 当成暂时失败，掩盖这条命令已经从协议里消失这件事。
        guard let method = RPCMethod(rawValue: request.method) else {
            return RPCResponse.failure(id: request.id, message: "Unknown RPC method '\(request.method)'")
        }

        if coordinator.isApplyingFloatingGeometry {
            if method == .moveWindow || method == .resizeWindow {
                return RPCResponse.ok(id: request.id, data: .flat(["outcome": "busy"]))
            }
            // 结算期间也必须让 reconcile 走到调度器：闸门仍关着时它应成功返回 queued，
            // 而不是在协议层被误报成 busy 或通用失败。
            if method != .status && method != .reconcile {
                return RPCResponse.failure(id: request.id, message: "Server is busy applying floating geometry")
            }
        }

        switch method {
        case .status:
            // Counts cover both layers so `spool status` does not under-report
            // whatever the user can see managed on screen.
            let tiledCount = coordinator.tree.allWindowIDs.count
            let floatingCount = coordinator.floatingLayer.count
            let focusedIDStr = coordinator.focusedWindowID.map { String($0.rawValue) } ?? "none"

            // `tilingEnabled` 是真正的布尔，不再编码成 "true"/"false" 字符串：
            // 读的一方不必猜值的词汇表，`spool status` 读 `boolValue` 即可。
            return RPCResponse.ok(id: request.id, data: .object([
                "daemon": .string("running"),
                "version": .string(SpoolVersion.current),
                "tilingEnabled": .bool(coordinator.isEnabled),
                "managedWindows": .string("\(tiledCount + floatingCount)"),
                "tiledWindows": .string("\(tiledCount)"),
                "floatingWindows": .string("\(floatingCount)"),
                "focusedWindowID": .string(focusedIDStr)
            ]))

        case .reconcile:
            // ran/queued/disabled 都是调度器给出的有效结论，不是 RPC 失败；CLI 据此选择成功退出码。
            let outcome = coordinator.requestReconcile()
            return RPCResponse.ok(id: request.id, data: .flat(["status": outcome.rawValue]))

        case .toggle:
            coordinator.toggleEnabled()
            return RPCResponse.ok(id: request.id, data: .object(["tiling": .bool(coordinator.isEnabled)]))

        case .focus:
            let dirStr = request.params?["direction"] ?? "right"
            switch dirStr.lowercased() {
            case "left", "h":
                coordinator.focusLeft()
            case "right", "l":
                coordinator.focusRight()
            case "up", "k":
                coordinator.focusUp()
            case "down", "j":
                coordinator.focusDown()
            case "parent", "p":
                coordinator.focusParent()
            case "child", "c":
                coordinator.focusChild()
            case "next", "n":
                coordinator.focusNext()
            case "prev":
                coordinator.focusPrev()
            case "floating", "float":
                coordinator.focusFloating()
            case "tiling", "tile":
                coordinator.focusTiling()
            default:
                return RPCResponse.failure(id: request.id, message: "Unknown focus direction '\(dirStr)'")
            }
            // The reported focus is the coordinator's, not the tree's: a float can
            // hold focus, and the tree knows nothing about it.
            let focusedStr = coordinator.focusedWindowID.map { String($0.rawValue) } ?? "none"
            return RPCResponse.ok(id: request.id, data: .flat(["focusedWindow": focusedStr]))

        case .moveWindow:
            let dirStr = request.params?["direction"] ?? "right"
            guard let direction = Self.parseDirection(dirStr) else {
                return RPCResponse.failure(id: request.id, message: "Unknown move direction '\(dirStr)'")
            }
            let outcome = coordinator.moveFloating(direction)
            // A refused write is reported as success with outcome "refused": the
            // command was accepted, the window simply would not move. Turning that
            // into an error would make "my dialog cannot move" look like a bug in
            // the daemon.
            return RPCResponse.ok(id: request.id, data: .flat([
                "outcome": outcome.map { String(describing: $0) } ?? "noFloatingFocus"
            ]))

        case .resizeWindow:
            let dirStr = request.params?["direction"] ?? "right"
            guard let direction = Self.parseDirection(dirStr) else {
                return RPCResponse.failure(id: request.id, message: "Unknown resize direction '\(dirStr)'")
            }
            let outcome = coordinator.resizeFloating(direction)
            return RPCResponse.ok(id: request.id, data: .flat([
                "outcome": outcome.map { String(describing: $0) } ?? "noFloatingFocus"
            ]))

        case .toggleFloating:
            let klass = coordinator.toggleFloating()
            return RPCResponse.ok(id: request.id, data: .flat([
                "layer": klass.map { String(describing: $0) } ?? "none"
            ]))

        case .rescue:
            // 载荷带上四个计数，不再只有一句 "rescued"：`success` 只表示这条请求被处理了，
            // 而窗口有没有真的回来，调用方只能从这几个数字里知道。
            //
            // `scanned` 与 `unreadable` 不是补充信息：只有 `offscreen` 时，"零个屏外窗口"既可能是
            // 真的没有，也可能是窗口都在而 Accessibility 一个位置都没答上来。后者必须报失败。
            // `refused` 不进载荷：它是 `offscreen - moved`，线上只传独立量，免得两个数各说一套。
            let outcome = coordinator.orphanRescue()
            return RPCResponse.ok(id: request.id, data: .object([
                "status": .string("rescued"),
                "scanned": .number(Double(outcome.scanned)),
                "offscreen": .number(Double(outcome.offscreen)),
                "moved": .number(Double(outcome.moved)),
                "unreadable": .number(Double(outcome.unreadable))
            ]))

        case .swap:
            // One RPC method, two forms. `direction` selects the focused-window swap;
            // `windowA` + `windowB` keeps the explicit two-ID swap. A request carrying
            // neither is rejected with both spellings in the message, so a user who
            // guessed a third form learns the two real ones.
            let params = request.params ?? [:]

            if let rawDirection = params["direction"] {
                guard let direction = Self.parseDirection(rawDirection) else {
                    return RPCResponse.failure(id: request.id, message: "Unknown swap direction '\(rawDirection)'")
                }
                guard let swapped = coordinator.tree.swapDirection(direction) else {
                    // Same contract as `moveWindow` / `resizeWindow`: the command was accepted,
                    // there is simply no neighbour to exchange with (tree edge with
                    // `focusWrapping` `.off`, or no focus at all). Reported as success with an
                    // outcome, never as an error: a direction key at the edge is not a bug.
                    return RPCResponse.ok(id: request.id, data: .flat(["outcome": "noNeighbour"]))
                }
                coordinator.applyLayout()
                return RPCResponse.ok(id: request.id, data: .flat([
                    "status": "swapped",
                    "windowA": String(swapped.0.rawValue),
                    "windowB": String(swapped.1.rawValue)
                ]))
            }

            // The id form is entered as soon as *either* side is present, so a request that
            // carries only `windowA` still gets the id form's own error instead of falling
            // through to the generic "neither form was given" message. That keeps the
            // baseline (`ea9d17a`) message "Missing or invalid windowA / windowB parameters"
            // for a half-specified pair, and covers both "one side missing" and "unparsable
            // value" with the one guard.
            if params["windowA"] != nil || params["windowB"] != nil {
                guard let wAStr = params["windowA"],
                      let wBStr = params["windowB"],
                      let wAUInt = UInt32(wAStr),
                      let wBUInt = UInt32(wBStr) else {
                    return RPCResponse.failure(id: request.id, message: "Missing or invalid windowA / windowB parameters")
                }
                coordinator.tree.swapWindows(WindowID(wAUInt), WindowID(wBUInt))
                coordinator.applyLayout()
                return RPCResponse.ok(id: request.id, data: .flat(["status": "swapped"]))
            }

            return RPCResponse.failure(
                id: request.id,
                message: "Missing parameters. Try 'swap direction:<left|right|up|down>' or 'swap windowA:<id> windowB:<id>'"
            )

        case .layout:
            let params = request.params ?? [:]
            guard let rawOrientation = params["orientation"] else {
                return RPCResponse.failure(
                    id: request.id,
                    message: "Missing 'orientation' parameter. Expected 'horizontal' or 'vertical'"
                )
            }
            guard let orientation = SplitOrientation.parseCommandWord(rawOrientation) else {
                return RPCResponse.failure(
                    id: request.id,
                    message: "Invalid orientation '\(rawOrientation)'. Expected 'horizontal' or 'vertical'"
                )
            }
            if coordinator.tree.setOrientation(orientation) {
                coordinator.applyLayout()
                return RPCResponse.ok(id: request.id, data: .flat([
                    "status": "changed",
                    "orientation": orientation.rawValue
                ]))
            } else {
                return RPCResponse.ok(id: request.id, data: .flat([
                    "status": "unchanged",
                    "orientation": orientation.rawValue
                ]))
            }

        case .quit:
            // 复原必须在这里、在应答之前同步跑完：`stop()` 里的 `exit(0)` 会抢在异步任务前面，
            // 而应答是在这个函数返回之后才写回套接字的。
            let unrestored = unrestoredBeforeQuit()
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.1) { [weak self] in
                self?.stop()
            }
            // 没有数字就不写这个键，不留一个撒谎的 0：见 `unrestoredBeforeQuit()`。
            var payload: [String: RPCValue] = ["status": .string("shutting_down")]
            if let unrestored {
                payload["unrestored"] = .number(Double(unrestored))
            }
            return RPCResponse.ok(id: request.id, data: .object(payload))

        }
    }

    // MARK: - Hotkeys

    /// 分发全局热键。Manual Reconcile 与 CLI 共用 RPC 分发表，其余动作仍直接走引擎。
    ///
    /// Manual Reconcile 的暂停与 Gate 判断只由 `TilingCoordinator.requestReconcile()` 调度器决定；
    /// 热键在这里构造同一条 RPC 请求，不能复制这些判断，否则两条入口迟早会漂移。
    @MainActor
    private func performHotkeyAction(_ action: GlobalHotkeyManager.Action) {
        // `quit` 不经过引擎：关掉的是整个 daemon。
        if case .quit = action {
            self.stop()
            return
        }

        guard let coordinator = self.coordinator else { return }

        switch action {
        case .reconcile:
            // 热键与 CLI 必须从同一个 RPC 命令入口进入：调度器的暂停判定与 Gate 选择只在
            // `requestReconcile()` 后面的同一条路径上发生。这里若直接调 `requestReconcile()`，
            // 就会绕开 RPC 层的忙碌判定，热键与命令行也就有了两套判据。
            _ = handleRPCRequest(RPCRequest(method: RPCMethod.reconcile.rawValue))
        case .focusLeft:
            coordinator.focusLeft()
        case .focusRight:
            coordinator.focusRight()
        case .focusUp:
            coordinator.focusUp()
        case .focusDown:
            coordinator.focusDown()
        case .focusParent:
            coordinator.focusParent()
        case .focusChild:
            coordinator.focusChild()
        case .toggleTiling:
            coordinator.toggleEnabled()
        case .focusFloating:
            coordinator.focusFloating()
        case .focusTiling:
            coordinator.focusTiling()
        case .toggleFloating:
            _ = coordinator.toggleFloating()
        case .quit:
            break  // 上面已处理，`switch` 必须穷尽。
        }
    }

    // MARK: - Signal Handlers

    /// Maps the CLI/RPC spellings onto a navigation direction.
    ///
    /// The table itself lives in `SpoolCore` (`Direction.parseCommandWord`), because the
    /// test target depends on `SpoolOS` + `SpoolCore` only and cannot reach this target.
    /// Kept as a named wrapper so `moveWindow` / `resizeWindow` / `swap` read the same.
    private static func parseDirection(_ raw: String) -> Direction? {
        Direction.parseCommandWord(raw)
    }

    private func setupSignalHandlers() {
        signal(SIGINT, SIG_IGN)
        signal(SIGTERM, SIG_IGN)

        let sigintSource = DispatchSource.makeSignalSource(signal: SIGINT, queue: .main)
        sigintSource.setEventHandler { [weak self] in
            self?.stop()
        }
        sigintSource.resume()

        let sigtermSource = DispatchSource.makeSignalSource(signal: SIGTERM, queue: .main)
        sigtermSource.setEventHandler { [weak self] in
            self?.stop()
        }
        sigtermSource.resume()

        // Retain both, or they are released at the end of this method and never fire.
        signalSources = [sigintSource, sigtermSource]
    }
}
