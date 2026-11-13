import Foundation
import AppKit
import SpoolOS
import SpoolCore
import SpoolLuaConfig
import SpoolSettings
import SpoolIPC

func printUsage() {
    print("""
    Spool - Modern macOS Tiling Window Manager (Swift + i3wm)

    Usage: spool <command> [arguments]

    Daemon Commands:
      run               Start the Spool core daemon with LPC / RPC server (default)

    CLI -> LPC / RPC Commands (interacts with running daemon):
      status            Check daemon status, system permissions, and managed window constraints
      focus <dir>       Move focus: left | right | up | down | parent | child | next | prev
      focus floating    Move focus into the floating layer (most recently used float)
      focus tiling      Move focus back to the tiling layer
      move <dir>        Nudge the focused floating window 20px: left | right | up | down
      resize <dir>      Grow/shrink the focused floating window 20px: left | right | up | down
      reconcile         Reconcile system facts without rebuilding the existing layout
      retile            Recompute active Z-order Dwindle layout on screen
      toggle            Toggle tiling on/off (enable / pause)
      toggleFloating    Toggle the focused window between the tiling tree and the floating layer
      rescue            Recall all offscreen windows back to screen center
      swap <dir>        Swap the focused window with the nearest window in that
                        direction: left | right | up | down (aliases h | l | k | j)
      swap <id1> <id2>  Swap positions of two windows in the container tree
      layout <orient>   Flip the focused container's orientation chain: horizontal | vertical
      quit              Gracefully terminate the running daemon
      rpc <method> [k:v] Send a custom JSON-RPC request over the local IPC socket

    Config Commands (operate on ~/.config/spool/init.lua, no daemon needed):
      config path       Print the config file path
      config check      Evaluate the config without touching any file
      config reset      Back up the current config and replace it with the bundled default
      config show       Print the bundled default config

    Application:
      SpoolApp          Run MenuBar status item GUI application:
                        $ swift run SpoolApp
    """)
}

func handleStatus() {
    print("========================================")
    print("  Spool System & Daemon Status          ")
    print("========================================")

    let axGranted = SpoolOS.isAccessibilityAuthorized
    let scGranted = SpoolOS.isScreenCaptureAuthorized
    print("Accessibility Permission:    \(axGranted ? "✅ Granted" : "❌ Denied")")
    print("Screen Recording Permission: \(scGranted ? "✅ Granted" : "⚠️ Optional (Previews)")")

    // Check daemon state via LPC
    if IPCClient.isDaemonRunning() {
        print("Daemon State (via LPC):      🟢 Active (/tmp/spool.sock)")
        if let response = try? IPCClient.call(method: "status"), response.success, let data = response.data {
            print("  - Version:         \(data["version"]?.stringValue ?? "?")")
            print("  - Tiling State:    \(data["tilingEnabled"]?.boolValue == true ? "Enabled" : "Paused")")
            print("  - Managed Windows: \(data["managedWindows"]?.stringValue ?? "0")")
            print("  - Focused Window:  #\(data["focusedWindowID"]?.stringValue ?? "none")")
        }
    } else {
        print("Daemon State (via LPC):      ⚪️ Not Running (start with 'spool run')")
    }

    print("\nActive System Windows:")
    let desktop = SystemDesktop()
    let windows = desktop.windows(filter: .standardVisible, on: nil)
    if windows.isEmpty {
        print("  (No visible application windows detected)")
    } else {
        for facts in windows {
            let live = desktop.window(facts.id)
            let app = facts.appName ?? "Unknown"
            let title = live?.title ?? "<untitled>"
            let frameStr = live?.frame.map { "\(Int($0.width))x\(Int($0.height)) at (\(Int($0.x)), \(Int($0.y)))" } ?? "unknown"
            let limits = desktop.limits(of: facts.id)
            let minW = limits.minWidth.map { "\(Int($0))" } ?? "none"
            let minH = limits.minHeight.map { "\(Int($0))" } ?? "none"
            let maxW = limits.maxWidth.map { "\(Int($0))" } ?? "none"
            let maxH = limits.maxHeight.map { "\(Int($0))" } ?? "none"

            print("  - [#\(facts.id.rawValue)] \(app): \"\(title)\"")
            print("    Frame: \(frameStr) | Min: \(minW)x\(minH) | Max: \(maxW)x\(maxH)")
        }
    }
    print("========================================\n")
}

func handleFocus(args: [String]) {
    guard let direction = args.first else {
        print("Error: Missing direction. Expected: left, right, up, down, parent, child, next, prev")
        exit(1)
    }

    do {
        let resp = try IPCClient.call(method: "focus", params: ["direction": direction])
        if resp.success {
            print("✅ Focus shifted \(direction). Current focused window: #\(resp.data?["focusedWindow"]?.stringValue ?? "none")")
        } else {
            print("❌ Failed: \(resp.error ?? "Unknown error")")
        }
    } catch {
        print("❌ Could not connect to Spool daemon via LPC socket. Is 'spool run' running?")
    }
}

/// Manual Reconcile 的 CLI 出口。
///
/// `ran`、`queued`、`disabled` 都是请求被正常处理的三种结果，因此都使用退出码 0；只有传输失败、
/// unknown method 或响应协议损坏才算失败。`queued` 不是让调用方重试的指令，脏标记已在 daemon 里保留，
/// 下一趟定时检查会处理。
func handleReconcile() {
    do {
        let resp = try IPCClient.call(method: RPCMethod.reconcile.rawValue)
        guard resp.success else {
            print("❌ Failed: \(resp.error ?? "Unknown error")")
            exit(1)
        }
        guard let rawStatus = resp.data?["status"]?.stringValue,
              let status = ReconcileOutcome(rawValue: rawStatus) else {
            print("❌ Invalid reconcile response: missing or unknown status")
            exit(1)
        }

        switch status {
        case .ran:
            print("✅ Reconcile ran.")
        case .queued:
            print("⏳ Reconcile queued until layout gates open.")
        case .disabled:
            print("⏸ Reconcile disabled: tiling is paused.")
        }
    } catch {
        print("❌ Could not connect to Spool daemon via LPC socket. Is 'spool run' running?")
        exit(1)
    }
}

func handleRetile() {
    do {
        let resp = try IPCClient.call(method: "retile")
        if resp.success {
            print("✅ Desktop layout recomputed and applied.")
        } else {
            print("❌ Failed: \(resp.error ?? "Unknown error")")
        }
    } catch {
        print("❌ Could not connect to Spool daemon via LPC socket. Is 'spool run' running?")
    }
}

func handleToggle() {
    do {
        let resp = try IPCClient.call(method: "toggle")
        if resp.success {
            print("✅ Tiling state toggled: \((resp.data?["tiling"]?.boolValue == true) ? "Enabled" : "Paused")")
        } else {
            print("❌ Failed: \(resp.error ?? "Unknown error")")
        }
    } catch {
        print("❌ Could not connect to Spool daemon via LPC socket. Is 'spool run' running?")
    }
}

/// Handles `spool toggleFloating`.
///
/// The daemon answers `layer` with `tiled`, `floating`, or `none`. `none` means
/// there was no window to move, which is the same contract as `moveWindow`'s
/// `noFloatingFocus`: the command was accepted, so it must not print as ❌.
func handleToggleFloating() {
    do {
        let resp = try IPCClient.call(method: "toggleFloating")
        if resp.success {
            let layer = resp.data?["layer"]?.stringValue ?? "none"
            switch layer {
            case "tiled":
                print("✅ Focused window is now tiled.")
            case "floating":
                print("✅ Focused window is now floating.")
            case "none":
                // The command was accepted; there was simply no window to move. Same contract as
                // `moveWindow`'s `noFloatingFocus`: not an error, so no ❌ and exit status 0.
                print("↔️  Toggle floating: no switchable window is focused.")
            default:
                // A layer this CLI does not know. Say so instead of guessing: claiming "no window"
                // here would assert something we have not verified.
                print("⚠️  Toggle floating: daemon reported an unknown layer '\(layer)'.")
            }
        } else {
            print("❌ Failed: \(resp.error ?? "Unknown error")")
        }
    } catch {
        print("❌ Could not connect to Spool daemon via LPC socket. Is 'spool run' running?")
    }
}

/// Handles `spool rescue`.
///
/// 成功率不能只问 `resp.success`：那只说明 daemon 处理了这条请求。一个窗口都没召回来时它同样是
/// `true`，这就是用户实际遇到过的那种假成功。真相只有载荷里的四个计数，文案与退出码由
/// `RescueSummary` 决定（在 `SpoolCore`，所以有测试）。
func handleRescue() {
    do {
        let resp = try IPCClient.call(method: "rescue")
        guard resp.success else {
            print("❌ Failed: \(resp.error ?? "Unknown error")")
            return
        }
        // 缺任何一个计数就不许猜：宁可报失败，也不把"不知道"当成"水到渠成"。
        //
        // 错配有两个方向：旧 daemon + 新 CLI（旧载荷没有 `scanned` / `unreadable`），以及新
        // daemon + 旧 CLI（旧代码只认已经被删掉的那个键，于是只看 `resp.success`）。这句文案要
        // 同时指到两边，否则用户按提示把 daemon 重装一遍，问题仍在这个 CLI 上。
        guard
            let scanned = resp.data?["scanned"]?.doubleValue,
            let offscreen = resp.data?["offscreen"]?.doubleValue,
            let moved = resp.data?["moved"]?.doubleValue,
            let unreadable = resp.data?["unreadable"]?.doubleValue
        else {
            print("❌ Failed: rescue returned no outcome counts "
                + "(is the daemon or the CLI out of date? the rescue payload keys changed)")
            exit(1)
        }

        let summary = RescueSummary.describe(
            scanned: Int(scanned),
            offscreen: Int(offscreen),
            moved: Int(moved),
            unreadable: Int(unreadable)
        )
        print(summary.message)
        if summary.isFailure { exit(1) }
    } catch {
        print("❌ Could not connect to Spool daemon via LPC socket. Is 'spool run' running?")
    }
}

/// Usage line shared by `printUsage()` and the `swap` argument errors, so the two
/// spellings are never described differently in two places.
let swapUsage = """
Usage:
  spool swap <dir>              Swap the focused window with the nearest window in that
                                direction: left | right | up | down (aliases h | l | k | j)
  spool swap <id1> <id2>        Swap positions of two explicit window IDs
"""

/// Handles both `swap` forms.
///
/// The form is chosen on argument count, not on daemon state: two or more arguments is
/// always the explicit two-ID swap, and a single argument is a direction only when it is
/// one of the shared direction words. A single non-direction argument (`spool swap 12345`)
/// is rejected here, in the CLI, with the two real usages — not forwarded to the daemon,
/// where the user would only see "❌ Failed: ..." and no hint about the correct spelling.
func handleSwap(args: [String]) {
    if args.count >= 2 {
        handleSwapWindows(args)
        return
    }

    guard let word = args.first else {
        print(swapUsage)
        exit(1)
    }

    // The CLI never turns the word into a `Direction`; it only asks the shared table
    // (`Direction.parseCommandWord`, `SpoolCore`) whether this word is a direction at
    // all, then forwards the raw string. The daemon stays the single place that decides
    // what a direction means, so `spool swap Left` and `spool swap left` behave alike.
    guard Direction.parseCommandWord(word) != nil else {
        print(swapUsage)
        exit(1)
    }

    do {
        let resp = try IPCClient.call(method: "swap", params: ["direction": word])
        if resp.success {
            // A tree edge with `focusWrapping` off answers success + "noNeighbour":
            // nothing to swap is not a failure, so it must not print as one.
            if resp.data?["outcome"]?.stringValue == "noNeighbour" {
                print("↔️  Swap \(word): no window in that direction.")
            } else {
                let a = resp.data?["windowA"]?.stringValue ?? "?"
                let b = resp.data?["windowB"]?.stringValue ?? "?"
                print("✅ Swapped windows #\(a) and #\(b) (\(word)).")
            }
        } else {
            print("❌ Failed: \(resp.error ?? "Unknown error")")
        }
    } catch {
        print("❌ Could not connect to Spool daemon via LPC socket. Is 'spool run' running?")
    }
}

/// The explicit two-ID form: unchanged behaviour, just lifted out of `handleSwap`.
func handleSwapWindows(_ args: [String]) {
    do {
        let resp = try IPCClient.call(method: "swap", params: ["windowA": args[0], "windowB": args[1]])
        if resp.success {
            print("✅ Swapped windows #\(args[0]) and #\(args[1]).")
        } else {
            print("❌ Failed: \(resp.error ?? "Unknown error")")
        }
    } catch {
        print("❌ Could not connect to Spool daemon via LPC socket. Is 'spool run' running?")
    }
}

/// Usage text for the `layout` command, shown when arguments are missing or invalid.
let layoutUsage = """
Usage:
  spool layout <orient>         Flip the focused container's orientation chain:
                                horizontal | vertical
"""

/// Handles `spool layout <orient>`.
///
/// Flips the orientation chain of the focused container's ancestor splits.
/// Valid words are "horizontal" or "vertical" (case-insensitive).
/// Missing or illegal words print usage and exit(1) without contacting the daemon.
func handleLayout(args: [String]) {
    guard let word = args.first, args.count == 1, SplitOrientation.parseCommandWord(word) != nil else {
        print(layoutUsage)
        exit(1)
    }

    do {
        let resp = try IPCClient.call(method: "layout", params: ["orientation": word])
        if resp.success {
            let status = resp.data?["status"]?.stringValue ?? ""
            let orientation = resp.data?["orientation"]?.stringValue ?? word
            if status == "unchanged" {
                print("↔️  Layout unchanged: focused container's ancestor split is already \(orientation).")
            } else {
                print("✅ Flipped orientation chain for focused container (target: \(orientation)).")
            }
        } else {
            print("❌ Failed: \(resp.error ?? "Unknown error")")
        }
    } catch {
        print("❌ Could not connect to Spool daemon via LPC socket. Is 'spool run' running?")
    }
}

func handleMove(args: [String]) {
    guard let direction = args.first else {
        print("Error: Missing direction. Expected: left, right, up, down")
        exit(1)
    }
    do {
        let resp = try IPCClient.call(method: "moveWindow", params: ["direction": direction])
        if resp.success {
            // A refused write is not an error: the window simply would not move.
            let outcome = resp.data?["outcome"]?.stringValue ?? "unknown"
            print("↔️  Move \(direction): \(outcome)")
        } else {
            print("❌ Failed: \(resp.error ?? "Unknown error")")
        }
    } catch {
        print("❌ Could not connect to Spool daemon via LPC socket. Is 'spool run' running?")
    }
}

func handleResize(args: [String]) {
    guard let direction = args.first else {
        print("Error: Missing direction. Expected: left, right, up, down")
        exit(1)
    }
    do {
        let resp = try IPCClient.call(method: "resizeWindow", params: ["direction": direction])
        if resp.success {
            let outcome = resp.data?["outcome"]?.stringValue ?? "unknown"
            print("⤢  Resize \(direction): \(outcome)")
        } else {
            print("❌ Failed: \(resp.error ?? "Unknown error")")
        }
    } catch {
        print("❌ Could not connect to Spool daemon via LPC socket. Is 'spool run' running?")
    }
}

/// 退出请求的超时：复原是在应答**之前**跑的，所以这条请求要等到窗口全部搬完才回。
///
/// `IPCClient.call` 的默认超时是 3 秒，而复原最坏是每窗口 3 次尝试 × 0.3s：窗口一多，命令行会在
/// daemon 还在搬窗口的时候先超时，用户看到"daemon is not running"，事实却是它正在收尾。
func handleQuitDaemon() {
    do {
        // 直接构造请求，不走 `call` 的默认 3 秒。
        let request = RPCRequest(method: "quit")
        let resp = try IPCClient.send(request: request, timeoutSeconds: quitRestoreTimeoutSeconds)
        if resp.success {
            // 没复原的窗口数由 daemon 在应答里回传。缺这个键（引擎从未起来）按 0 处理：那种情况下
            // 本进程没有停放过任何窗口。
            let unrestored = Int(resp.data?["unrestored"]?.doubleValue ?? 0)
            if unrestored > 0 {
                print("⚠️  Spool daemon terminated, but \(unrestored) window(s) could not be moved back on screen.")
                print("   See `log show --predicate 'subsystem == \"com.spool\"'` for which ones and why.")
            } else {
                print("✅ Spool daemon terminated.")
            }
        } else {
            print("❌ Failed: \(resp.error ?? "Unknown error")")
        }
    } catch {
        print("❌ Spool daemon is not running.")
    }
}

/// `spool quit` 等复原跑完的上限。比最坏情况（窗口数 × 3 × 0.3s）宽得多，只是不让命令行无限等。
let quitRestoreTimeoutSeconds = 30

func handleGenericRPC(args: [String]) {
    guard let method = args.first else {
        print("Usage: spool rpc <method> [key:value ...]")
        exit(1)
    }

    var params: [String: String] = [:]
    for param in args.dropFirst() {
        let parts = param.split(separator: ":", maxSplits: 1).map(String.init)
        if parts.count == 2 {
            params[parts[0]] = parts[1]
        }
    }

    do {
        let resp = try IPCClient.call(method: method, params: params.isEmpty ? nil : params)
        if let json = try? JSONEncoder().encode(resp), let jsonStr = String(data: json, encoding: .utf8) {
            print(jsonStr)
        }
    } catch {
        print("❌ RPC call failed: \(error)")
    }
}

/// Usage text for `spool config`, shared by the no-argument and unknown-subcommand paths.
let configUsage = """
Usage:
  spool config path     Print the config file path
  spool config check    Evaluate the config without touching any file
  spool config reset    Back up the current config and replace it with the bundled default
  spool config show     Print the bundled default config
"""

/// Handles `spool config <path|check|reset|show>`.
///
/// All four commands run entirely in this process: they only read, evaluate or write the
/// configuration file, and the daemon reads that file once at startup with no hot reload
/// (`.scratch/lua-config/spec.md` §6). None of them needs the LPC socket, and none of them adds
/// an RPC method.
///
/// The filesystem work itself lives in `SpoolLuaConfig`'s `ConfigFileOperations`, because
/// `config reset` rewrites the user's configuration file and that operation has to be covered
/// by tests, which cannot reach this executable target. Everything below is printing only.
func handleConfig(args: [String]) {
    guard let subcommand = args.first, args.count == 1 else {
        print(configUsage)
        exit(1)
    }

    let path = ConfigFileOperations.userConfigPath

    switch subcommand {
    case "path":
        // Printed whether or not the file exists: the path is a constant, not a lookup.
        print(path)

    case "check":
        // Read-only by contract. `ConfigFileOperations.check` never creates, backs up or
        // rewrites anything — it deliberately does not use `LayoutConfig.load(from:)`, which
        // creates the file from the bundled default when it is missing.
        do {
            try ConfigFileOperations.check(at: path)
            print("ok")
        } catch {
            printConfigError(error)
            exit(1)
        }

    case "reset":
        do {
            let report = try ConfigFileOperations.reset(at: path)
            print("✅ Reset \(report.path) from the bundled default")
            if let backupPath = report.backupPath {
                print("   Previous config backed up to \(backupPath)")
            }
            print("   Restart the daemon for it to take effect.")
        } catch {
            printConfigError(error)
            exit(1)
        }

    case "show":
        do {
            // Written verbatim rather than through `print`, which would add a newline the
            // file may already end with. `spool config show` must match
            // `Sources/SpoolLuaConfig/Resources/default.lua` byte for byte.
            FileHandle.standardOutput.write(Data(try ConfigFileOperations.bundledDefault().utf8))
        } catch {
            printConfigError(error)
            exit(1)
        }

    default:
        print(configUsage)
        exit(1)
    }
}

/// Writes one `spool: `-prefixed diagnostic line for a `config` failure to `stderr`.
///
/// `stderr`, not `stdout`: the successful output of these commands is data a script may read,
/// so an error must not look like data.
func printConfigError(_ error: Error) {
    FileHandle.standardError.write(Data("spool: \(error)\n".utf8))
}

let args = Array(CommandLine.arguments.dropFirst())
let command = args.first ?? "run"
let commandArgs = Array(args.dropFirst())

switch command {
case "--version", "-v", "version":
    print("\(SpoolVersion.buildName) \(SpoolVersion.current)")

case "--help", "-h", "help":
    printUsage()

case "status":
    handleStatus()

case "focus":
    handleFocus(args: commandArgs)

case "reconcile":
    handleReconcile()

case "retile":
    handleRetile()

case "move":
    handleMove(args: commandArgs)

case "resize":
    handleResize(args: commandArgs)

case "toggle":
    handleToggle()

case "toggleFloating":
    handleToggleFloating()

case "rescue":
    handleRescue()

case "swap":
    handleSwap(args: commandArgs)

case "layout":
    handleLayout(args: commandArgs)

case "quit":
    handleQuitDaemon()

case "rpc":
    handleGenericRPC(args: commandArgs)

case "config":
    handleConfig(args: commandArgs)

case "run":
    SpoolServer.shared.start()

default:
    print("Unknown command: '\(command)'\n")
    printUsage()
    exit(1)
}
