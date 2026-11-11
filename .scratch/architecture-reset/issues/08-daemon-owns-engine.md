# 08 — daemon 独占引擎，菜单栏应用退成纯外壳

Status: resolved
Blocked by: 07

## 目标

`spool` 成为唯一引擎宿主。菜单栏应用只当通信客户端：启动时若没有 daemon 就尝试拉起，菜单提供启动与停止。

## 背景

菜单栏应用今天有两条互斥运行路径：发现 daemon 就只当客户端，发现不到就在自己进程里起一个完整引擎。后一条意味着两个进程可以同时拥有引擎，同时写窗口几何、同时注册全局事件监听、同时立替身窗口，而两边打的日志无法区分是谁做的。

同一份代码里还有第二个错位：全局热键挂在菜单栏应用侧，于是"daemon 在前台单独跑"时快捷键不生效——而规格与帮助文本都说 daemon 可以单独跑。

## 范围

- 菜单栏应用删除引擎宿主路径：相关字段、分支、终止时的引擎停止调用、以及对引擎公开命令的十四个直接调用全部改走通信。
- 菜单栏应用启动时若发现没有 daemon，尝试拉起它。
- 菜单提供两个动作：启动 daemon、停止 daemon。**不提供"重启"**——重启等于按活跃顺序重排，会丢掉用户调好的布局，文案不得暗示相反。
- 全局热键移到 daemon 侧。
- 引擎宿主侧补一个"已被占用"的明确判定，避免手工再起第二个。

## 测试

- 菜单栏应用不再依赖引擎模块，也不再依赖 Lua 配置模块（构建层面验证）。做 01 号时发现它今天同时依赖两者。
- 通信层已有往返测试覆盖"客户端发命令、服务端执行"这条路径，本次不新增引擎侧测试。
- 热键映射的既有测试随代码移动，不改断言。

## 验收

- 菜单栏应用的依赖里没有引擎模块，也没有 Lua 配置模块。
- 引擎公开命令在菜单栏应用侧不再被直接调用。
- 全局热键在只有 daemon 运行时生效。
- 全部测试通过，测试数量不减少。

## 不在范围

- 菜单栏应用的界面改版。
- 开机自启、服务注册、守护进程化。
- 布局持久化（重启仍按活跃顺序重排）。

## Answer

**提交**：`385db3c`（`IPCServer` + `SpoolServer`），`9a36e79`（`AppDelegate` + `Package.swift`）。
分支 `ticket/08-daemon-owns-engine`，HEAD `9a36e79`。

**做了什么**

- `IPCServer.start()` 先 connect 探测一次：连得上就抛 `POSIXError(.EADDRINUSE)`，
  连不上（`ECONNREFUSED` 是残留套接字文件、`ENOENT` 是根本没有文件）才 `unlink` 再 bind。
  探测逻辑写成 `private static func isSocketLive(_:)`，没有复用
  `IPCClient.isDaemonRunning()`：服务端要区分"连得上"（冲突，抛错）与"连不上"（可以清场），
  客户端只关心布尔值。
- `SpoolServer.start()` 在 `IPCServer.start()` 之前加跨进程判定
  `IPCClient.isDaemonRunning()`：占着套接字就打印一行说明并 `return`，且**不置**
  `isRunning`（本进程确实没有在服务）。进程内的 `guard !isRunning` 保持原样，两层各挡一层。
- 热键由 daemon 装上：`coordinator.start()` 之后取**同一份** `LayoutConfig`（原本
  `TilingCoordinator(config: LayoutConfig.load())` 只读一次，现在先存进 `config` 局部量再喂给
  coordinator 与 `setBindings`，仍然只读一次），`setBindings` + `onAction` + `start()`。
  `performHotkeyAction` 把十二个 `GlobalHotkeyManager.Action` 一一映射到 coordinator 的既有方法；
  `quit` 不进引擎，直接 `self.stop()`。`SpoolServer.stop()` 里 `GlobalHotkeyManager.shared.stop()`
  放在 `coordinator?.stop()` **之前**：反过来的话窗口还原期间按下的和弦还会打到已停的引擎。
- `AppDelegate.swift` 整个重写：删 `import SpoolCore` / `import SpoolLuaConfig` / `import SpoolKit` /
  `import SpoolSettings`、删 `coordinator` 字段、删 `isConnectedToExternalDaemon`、删权限检查、
  删 `setupGlobalHotkeys` 与 `callDaemonOrCoordinator`。新增 `daemonRunning` / `daemonProcess` /
  `send(_:_:)` / `launchDaemon()` / `daemonExecutableURL()` / `pollForDaemon()` / `updateStatusItem()` /
  `refreshTilingState()`。所有菜单动作统一走 `send`，失败即把 `daemonRunning` 置 false 并刷新图标。
- 菜单按定稿映射表改：`Enable Tiling`→`toggle`、`Retile`→`retile`、八个焦点项→`focus` +
  `direction`（含 `floating` / `tiling`）、`toggleFloating`→`toggleFloating`、`Rescue Windows`→`rescue`、
  `Quit Spool`→`quit`（再 `NSApp.terminate`）。daemon 生命周期只留 `Start Daemon` / `Stop Daemon`，
  没有"重启"。状态栏图标 `"🪟"` / `"⚪️"`，`toolTip` 与菜单里一行只读的 `Daemon: running|not running`
  同步变化；`Enable Tiling` 的勾选状态从 `status` 的 `tilingEnabled` 读（07 起是真正的布尔）。
  顶部标题项（`Spool Window Manager`，决定稿里称作"Spool Version 头部项"）保持
  `isEnabled = false`。
  `applicationWillTerminate` 只 `terminate()` 自己拉起的 `daemonProcess`，用户手工起的 daemon
  不因关掉图标而死。
- `Package.swift`：`SpoolApp` 的 `dependencies` 收缩成 `["SpoolIPC"]`。

**四个定稿决定的落地**

1. 热键留在 `SpoolCore`，由 daemon 启动 —— 按决定 1 逐条照做（`Server.swift` 加装热键、
   `stop()` 先停热键、`KeyBindingTests` 一个字未改）。
2. "已被占用"两层判定 —— 按决定 2 照做：进程内 `guard !isRunning` 保留，跨进程判定在
   `IPCServer.start()` 之前，`IPCServer.start()` 先 connect 再 unlink。
3. `SpoolApp` 只当通信客户端 —— 按决定 3 照做，包括"不检查权限、改为菜单里显示 daemon 状态"。
4. `launchDaemon()` 三级回落 —— 按决定 4 照做；三级候选全都找不到时 `NSAlert` 把四个路径
   写进正文，不静默失败。

**为什么热键不能搬进 `spool` 可执行目标**

`Tests/SpoolKitTests/KeyBindingTests.swift` 直接引用 `GlobalHotkeyManager.shared`（`KeyBindingTests.swift:425`，
另有 `GlobalHotkeyManager.Action(configured)` 的往返断言在 `:84`）。测试目标只能依赖**库**目标，依赖不了可执行目标，所以
一旦把 `GlobalHotkeyManager` 移进 `Sources/spool`，那些既有断言就无处可写——只能删掉或改写成
对一个无处可用的实现，两种做法都会让"按键到动作"的映射失去唯一一处可验证的落点。
于是搬动的只有**调用方**（从 `AppDelegate` 换成 `SpoolServer`），单例仍住在 `SpoolCore`；
文件位置不变，`KeyBindingTests` 因此一条也不用移动。附带好处是 `GlobalHotkeyManager` 的
`Action` 枚举不必跨模块可见。

**验收硬线实测**

| 命令 | 输出 |
| --- | --- |
| `grep -rn "TilingCoordinator" Sources/SpoolApp` | 无命中（rc=1） |
| `grep -rn "SpoolCore\|SpoolLuaConfig" Sources/SpoolApp` | 无命中（rc=1） |
| `grep -rn "GlobalHotkeyManager" Sources/SpoolApp` | 无命中（rc=1） |
| `grep -rin "restart" Sources/SpoolApp` | 无命中（rc=1） |
| `grep -rn "GlobalHotkeyManager.shared.start" Sources/spool` | 1 处（`Server.swift:84`） |
| `Package.swift` 的 `SpoolApp.dependencies` | `["SpoolIPC"]` |

**测试**

`swift test`：330 条测试 / 29 个套件全绿（含 `Configured key bindings` 套件，断言未改）。
pre-commit 的声明计数 **448 → 448，未变**（`git grep -ho -e '@Test' -e 'func test…(' -- 'Tests/**/*.swift'`）。
本次不新增引擎侧测试（ticket 明说），所以也没有红-绿循环可跑；TDD 在这里不适用。

**偏差**

- 无功能性偏差。两处措辞性选择：状态栏多了一行只读的 `Daemon: running|not running` 菜单项
  （决定 3 要求"在菜单里显示 daemon 状态"，另一处落地是 `toolTip`）；`pollForDaemon` 的
  超时按决定稿取 20 次 × 100ms，即约 2 秒，而不是决定稿括号里写的"0.5 秒内"——递归
  `asyncAfter` 的 20 次本就是 2 秒，两者只能取一个，取次数。
- `README.md` 未改：它只说 `swift run SpoolApp`，与现在的行为仍然一致。

**遗留**

- 菜单栏应用没有轮询 daemon 状态的定时器：`daemonRunning` 只在启动、`send` 失败、`Start/Stop
  Daemon` 时刷新。用户在终端里手工 `spool quit` 之后，图标要等到下一次菜单动作才会变成
  `⚪️`。这是一个已知的粗糙点，不属于本 ticket 的范围。
- `Sources/spool/Server.swift` 的 14 处 `print` 未动（06 明确）。

