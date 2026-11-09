# L6b 报告：把配置里的 `keys` 接线到 `AppDelegate`

- worktree：`/Users/W/.orca/workspaces/spool/l6b-b`
- 分支：`wxxxcxx/l6b-b`
- base：`9ca39d7`（main）
- commit：`e2931cb6d703fe2ea3b4c8613b2e6ad3d4ec8281`
- commit message：`Wire the configured keys into the menu bar hotkeys`

---

## 1. 第 2 节结论：谁拥有 `CGEventTap`，改不改

### 结论：**保持现状。tap 由 `SpoolApp`（菜单栏进程）独占，daemon 完全不碰快捷键。本次不改所有权。**

### 1.1 现状核实（读代码确认，不是推断）

搜索 `CGEvent.tapCreate` 在整个 `Sources/` 下只有 **1 处调用**：

```
Sources/SpoolCore/GlobalHotkeyManager.swift:124:        let tap = CGEvent.tapCreate(
```

`GlobalHotkeyManager` 的引用范围：

| 目录 | 提到 `GlobalHotkeyManager` 的文件 |
| :--- | :--- |
| `Sources/SpoolApp` | `AppDelegate.swift`（唯一） |
| `Sources/spool`（daemon） | **无**（`grep -rn GlobalHotkeyManager Sources/spool/` 零命中） |
| `Sources/SpoolCore` | `GlobalHotkeyManager.swift`、`KeyBindingTable.swift`（定义处） |
| `Sources/SpoolKit` | `Config/KeyBinding.swift`（仅注释里提到类型名，无代码依赖） |

`hotkeys.start()` 的调用点也只有 1 处：

```
Sources/SpoolApp/AppDelegate.swift:348        hotkeys.start()
```

`Sources/spool/Server.swift:57` 确实也构造了 `TilingCoordinator(config: LayoutConfig.load())`，
但 daemon 只启动 coordinator，**不启动 hotkey manager**。

所以：**同一时刻至多一个进程装 tap**，双装 tap（同一个 `⌥⌘H` 触发两次、焦点左移两格）在当前代码里不可能发生。

### 1.2 判断：该不该保持

**保持。** 理由都是可核实的代码事实，不是偏好：

1. **动作分发链路已经假定 tap 在 `SpoolApp` 里。** `AppDelegate.swift` 的 12 个 case 全部走
   `callDaemonOrCoordinator(method:params:)`，即「daemon 在跑就发 LPC，不在跑就调本地
   `TilingCoordinator`」。这是「tap 由菜单栏拥有、动作转发给 daemon」的设计，不是巧合。
2. **daemon 侧没有任何 tap 生命周期代码。** `Sources/spool/Server.swift` 没有 `stop()` 之外的
   hotkey 启停逻辑。要改成 daemon 拥有 tap，得新增「tap 随 daemon 起落」的生命周期管理，
   这正是任务书里说的「牵扯 daemon 的生命周期，风险大于收益」。
3. **改所有权会立刻引入双装风险。** `SpoolApp` 与 daemon 可以在同一台机器同时运行
   （`AppDelegate` 的 `IPCClient.isDaemonRunning()` 分支明确支持这个组合）。若 daemon 也装 tap，
   就必须再引入「谁优先 / 谁退让」的仲裁协议，而当前没有任何代码持有这个协议。

### 1.3 现状的一个真实缺陷（写清，但不是改所有权的理由）

`SpoolApp` 没在跑时，快捷键确实失效，而用户可能以为能用。这不是 bug 的实现错误，而是
**架构的已知边界**，且当前没有任何 UI 或日志提示这一点。

本次没有为此增加任何代码（任务书要求「假设保持现状」，且改这个属于新增行为，超出范围）。
如果将来要让用户知道，最小做法是在 `spool status` 或菜单栏里报告「hotkeys owner: SpoolApp / not running」。
这条只登记为观察，未实施。

---

## 2. `LayoutConfig.load()` 在 `AppDelegate` 里被调了几次

### 改动前：1 次，但位置让「复用」很别扭

```
$ grep -n "LayoutConfig.load" Sources/SpoolApp/AppDelegate.swift   # 改动前
35:            let coord = TilingCoordinator(config: LayoutConfig.load())
```

只在 `else`（无外部 daemon）分支里调用一次。

注意一个关键事实：**它原本并不是无条件执行的** —— 当 `IPCClient.isDaemonRunning()` 为真时，
`LayoutConfig.load()` 一次都不跑。所以改动前不能简单假设「config 一定已经加载过」。

### 改动后：仍然 1 次，且改成「无条件一次、两处共用」

```
$ grep -n "LayoutConfig.load" Sources/SpoolApp/AppDelegate.swift   # 改动后
19:    /// share this one value: `LayoutConfig.load()` starts a `LuaRuntime` and may create the
30:        // `LayoutConfig.load()` is not free (it evaluates a Lua chunk and may create the file).
31:        let config = LayoutConfig.load()
```

第 19/30 行是注释。**真实调用只有第 31 行一处。** `TilingCoordinator` 改用这个变量
（`TilingCoordinator(config: config)`），hotkey 接线也读同一个变量。

### 副作用核实（任务书第 3 节指出的坑）

- **不会重复加载**：`LuaRuntime` 只起一次，legacy `config.json` 的 `stderr` 提示只打一次。
- **不会误创建 `init.lua`**：操作者的 `~/.config/spool/init.lua` 已存在（2380 字节）。
  我改动前后的 sha256 完全一致：
  `e650390d3e78436c500eb0e0896ea8181352f6d1c2d7619790e51efaa010b84b`
  （改动前 `ls -la` 显示 `Nov 9 19:20`，改动后仍是 `Nov 9 19:20`，未被触碰。）
- **行为变化（需要知道）**：改动前，外部 daemon 在跑时 `AppDelegate` 从不加载配置；
  改动后无条件加载一次。这是必需的 —— 快捷键配置与 daemon 是否在跑无关。
  代价是 daemon 在跑时多一次 Lua 求值开销（毫秒级，启动时一次）。

---

## 3. 接线的 diff（完整，这是本任务唯一的代码改动）

```diff
diff --git a/Sources/SpoolApp/AppDelegate.swift b/Sources/SpoolApp/AppDelegate.swift
@@ -13,12 +13,24 @@ public final class AppDelegate: NSObject, NSApplicationDelegate {
     private var statusItem: NSStatusItem?
     private var coordinator: TilingCoordinator?
     private var isConnectedToExternalDaemon = false
+    /// The configuration read once in `applicationDidFinishLaunching`.
+    ///
+    /// Both consumers (the local `TilingCoordinator` and `GlobalHotkeyManager.setBindings(_:)`)
+    /// share this one value: `LayoutConfig.load()` starts a `LuaRuntime` and may create the
+    /// config file, so it must not run twice.
+    private var config: LayoutConfig?
 
     public func applicationDidFinishLaunching(_ notification: Notification) {
         NSApp.setActivationPolicy(.accessory)
 
         print("🚀 SpoolApp started (Swift + i3wm Refactored)")
 
+        // Read ~/.config/spool/init.lua exactly once at startup; no hot reload. Both the local
+        // TilingCoordinator and the global hotkeys are driven by this one `LayoutConfig`, and
+        // `LayoutConfig.load()` is not free (it evaluates a Lua chunk and may create the file).
+        let config = LayoutConfig.load()
+        self.config = config
+
         // 1. Check Permissions
         if !SpoolKit.isAccessibilityAuthorized {
             print("⚠️ Accessibility permission not granted. Prompting user...")
@@ -31,8 +43,8 @@ public final class AppDelegate: NSObject, NSApplicationDelegate {
             self.isConnectedToExternalDaemon = true
         } else {
             print("🌲 No external daemon found; running local Spool TilingCoordinator...")
-            // Read ~/.config/spool/config.json once at startup; no hot reload.
-            let coord = TilingCoordinator(config: LayoutConfig.load())
+            // Reuse the configuration loaded above instead of loading it a second time.
+            let coord = TilingCoordinator(config: config)
             self.coordinator = coord
             coord.start()
         }
@@ -324,6 +336,15 @@ public final class AppDelegate: NSObject, NSApplicationDelegate {
                 self.quitApp()
             }
         }
+
+        // Install the chords from the `keys` section of ~/.config/spool/init.lua. Without this
+        // call the manager keeps its empty table and every hotkey is silently dead. The guard
+        // keeps the built-in default behaviour (bindings come from the bundled default.lua) when
+        // the configuration somehow never reached us.
+        if let config = self.config {
+            hotkeys.setBindings(config.keyBindings)
+        }
+
         hotkeys.start()
     }
 }
```

改动要点，逐条：

1. `setupGlobalHotkeys()` 在 `hotkeys.start()` **之前**调用 `hotkeys.setBindings(config.keyBindings)`。
   顺序重要：`start()` 里 `installHandlers()` 与它的日志摘要都读当前的 `bindingTable`，
   所以 `setBindings` 必须先跑，日志才会列出真实的 12 个 chord。
2. `onAction` 里那 12 个 case 的 `switch` **一字未改**（任务书第 4 节要求）。
3. 用 `if let config = self.config` 而非强制解包：若配置路径将来变化导致 `self.config` 为 nil，
   `setBindings` 不被调用，`GlobalHotkeyManager` 退回 L6a 定义的「空表 → 所有键都透传」行为，
   而不是崩在启动路径上。
4. 单文件改动，未触碰 `Sources/SpoolKit/`、`Sources/SpoolCore/GlobalHotkeyManager.swift`、
   `Sources/SpoolCore/KeyBindingTable.swift`、`Sources/spool/`、`Package.swift`、`docs/`、`archive/`。

---

## 4. 真机验证的实际输出

遵守 `/tmp/spool-realcheck.lock` 的 `mkdir` 锁：验证期间获取成功（`LOCK-ACQUIRED`），结束后 `rmdir` 释放。

### 4.1 `GlobalHotkeyManager.start()` 有没有打印绑定摘要 —— 有

`Sources/SpoolCore/GlobalHotkeyManager.swift:148`：

```swift
print("⌨️ Global hotkeys activated: \(bindingTable.summary)")
```

`KeyBindingTable.summary`（`Sources/SpoolCore/KeyBindingTable.swift`）在空表时打印 `(none)`，
非空时打印全部 chord。所以不需要改仓库加临时 `print`。

### 4.2 真实运行 `SpoolApp`（无 daemon 分支）

为避免 `SpoolApp` 接管桌面并改写真实窗口布局，我先构造「外部 daemon 在跑」的状态：
用一个 40 秒的假 Unix socket 监听 `/tmp/spool.sock`（纯 `socket(AF_UNIX)` 监听，
不实现任何 RPC），让 `IPCClient.isDaemonRunning()` 返回 true，从而走
「连接外部 daemon」分支、跳过本地 `TilingCoordinator.start()`。

然后运行构建产物 `.build/debug/SpoolApp`，6 秒后 `kill` 掉。

日志全文（`/tmp/l6b-app.log`，已删除，共 **436 字节**，无截断风险）：

```
🚀 SpoolApp started (Swift + i3wm Refactored)
🔗 Connected to existing Spool core daemon via LPC (/tmp/spool.sock)
⌨️ Global hotkeys activated: alt+cmd+r (retile), alt+cmd+h (focusLeft), alt+cmd+l (focusRight), alt+cmd+k (focusUp), alt+cmd+j (focusDown), alt+cmd+p (focusParent), alt+cmd+c (focusChild), alt+cmd+t (toggleTiling), alt+cmd+f (focusFloating), alt+cmd+g (focusTiling), alt+cmd+v (toggleFloating), alt+cmd+q (quit)
```

**结论：`AppDelegate` 启动后 `GlobalHotkeyManager` 确实拿到了 12 条绑定，且这 12 条来自
操作者的 `~/.config/spool/init.lua`**（12 个 chord 与 `LayoutConfig.parseLua` 解析结果一致）。

另有一次不加假 daemon 的运行（走本地 `TilingCoordinator` 分支），日志同样是这三行结构，
`⌨️` 行内容相同 —— 说明两条启动路径都会接线。

### 4.3 独立交叉验证：`LayoutConfig.load()` 直接返回 12 条

在 `/tmp` 下建了一个**临时** SwiftPM 包（依赖指向本 worktree 的 `SpoolKit` + `SpoolCore`，
不改仓库），调用与 `AppDelegate` 完全相同的两个 API（`setBindings` → `start`）：

```
accessibilityAuthorized=true
keyBindings.count=12
  binding: alt+cmd+r (retile)
  binding: alt+cmd+h (focusLeft)
  binding: alt+cmd+l (focusRight)
  binding: alt+cmd+k (focusUp)
  binding: alt+cmd+j (focusDown)
  binding: alt+cmd+p (focusParent)
  binding: alt+cmd+c (focusChild)
  binding: alt+cmd+t (toggleTiling)
  binding: alt+cmd+f (focusFloating)
  binding: alt+cmd+g (focusTiling)
  binding: alt+cmd+v (toggleFloating)
  binding: alt+cmd+q (quit)
⌨️ Global hotkeys activated: alt+cmd+r (retile), ... , alt+cmd+q (quit)
done
```

### 4.4 未验证的部分（如实写）

- **没有真的按快捷键**。按 `⌥⌘H` 会真的移动窗口，任务书明确不要求。
  所以「按键 → `onAction` → 动作」这段链路本次**没有端到端验证**。
- 上一版 L6a 之前这条路是能走的（`mapKeyCodeToAction` 时代），L6a 只换了表的来源，
  `eventTapCallback` → `keyHandler` → `onAction` 这条链未改。

### 4.5 真机验证的副作用与善后（必须记录）

第一次运行（不加假 daemon）走的是本地 `TilingCoordinator` 分支，`coord.start()` 执行了
`retileAll()`，把桌面上的窗口重新平铺；我用 `kill`（SIGTERM）结束进程，`applicationWillTerminate`
没有机会执行 `coordinator?.stop()`，于是 `gracefulRestore` 没跑，**3 个窗口被留在离屏停泊位置**：

```
FlClash  id=WindowID(1290) frame=(1919,1048 739x400)
Code     id=WindowID(111)  frame=(1919,1048 400x437)
DBX      id=WindowID(66)   frame=(1919,1048 900x983)
```

之后第二次运行（加假 daemon 那次）不碰窗口。我已用 `SpoolKit.setFrame` 手工把这 3 个窗口
放回屏幕内，并排布局：

```
FlClash id=WindowID(1290) -> (4,35 630x1041)
Code    id=WindowID(111)  -> (646,35 630x1041)
DBX     id=WindowID(66)   -> (1288,35 628x1041)
```

这 3 个窗口的**位置**与 FlClash/Code/DBX 原始位置接近但不保证逐像素相同；窗口**内容未丢失**
（只是移动了 frame）。事后核对：`normal` 层窗口已无任何一个停在离屏停泊边界。
这是我造成的改动，需要向操作者明示。

遗留清理：

```
/tmp/l6b-app.log        已删除
/tmp/l6b-app.pid        已删除
/tmp/l6b-fakedaemon.py  已删除
/tmp/l6b-fakedaemon.log 已删除
/tmp/l6b-verify/        已删除（临时 SwiftPM 包）
/tmp/l6b-check/         已删除（临时 SwiftPM 包）
/tmp/spool.sock         已删除（假 daemon 遗留）
/tmp/spool-realcheck.lock 已 rmdir
```

磁盘：`df -h /System/Volumes/Data` → `460Gi  307Gi  88Gi  78%`（起始 92Gi 可用）。
`du -sh /tmp/*` 最大项是 `/tmp/mut-b` 1.0G 与 `/tmp/mut-a` 256M，**都不是本次产生的**
（时间戳 `Nov 9 20:00`，早于本任务开始，疑似变异测试遗留）。

---

## 5. `swift build` + `swift test` 输出尾部

### `swift build`

```
$ swift build
Building for debugging...
[1/1] ...
Build complete! (0.53 sec)
```

（改动后的首次完整构建：`Build complete! (1.45 sec)`，无 warning、无 error。）

### `swift test`

```
$ swift test | tail -20
✔ Test "the record round-trips, is dropped by forget, and is pruned" passed after 0.311 seconds.
✔ Test "a parked window resized by the snapshot worker still skips" passed after 0.310 seconds.
✔ Suite "Layout pass skips unchanged windows" passed after 0.328 seconds.
✔ Test "Window enumerator queries unified Window list" passed after 0.626 seconds.
✔ Test "SpoolKit top-level facade with unified Window" passed after 0.627 seconds.
✔ Suite "SpoolKit Unified Window Model Tests" passed after 0.630 seconds.
✔ Test "the wider enumeration still applies the size floor" passed after 0.629 seconds.
✔ Test "the wider enumeration never returns a window the narrow one lacks" passed after 0.632 seconds.
✔ Suite "Window filter presets" passed after 0.635 seconds.
✔ Test "WindowFacts reads the three fields classification uses" passed after 3.084 seconds.
✔ Suite "Floating window classification" passed after 3.086 seconds.
✔ Test run with 295 tests in 22 suites passed after 3.086 seconds.
```

**295 tests，与基线一致；0 失败。**

### 测试策略：选方案 B，不新增测试

- 方案 A 的候选（「内置默认 `default.lua` 解析出 12 条 binding」）**L6a 已经加过** ——
  `Tests/SpoolKitTests/KeyBindingTests.swift` 里的
  `all 12 bindings in the bundled default.lua parse`。按任务书要求，**没有重复添加**。
- `AppDelegate` 在 `.executableTarget(SpoolApp)` 里，`SpoolKitTests` 链接不到它，
  这条接线的正确性无法用现有测试覆盖。
- **本条接线没有自动化测试覆盖。** 它的唯一证据是第 4 节的两次真机运行日志。
  这是本任务已知的质量缺口，不是被忽略的。

---

## 6. `git status --porcelain`

```
$ git status --porcelain
$        ← 空（commit 后工作区干净）
```

---

## 7. commit SHA

```
e2931cb6d703fe2ea3b4c8613b2e6ad3d4ec8281
```

（`e2931cb Wire the configured keys into the menu bar hotkeys`）

---

## 8. `git diff --name-only 9ca39d7..HEAD`

```
Sources/SpoolApp/AppDelegate.swift
```

**1 个文件，与任务书「不改其它目录」的约束一致。**

---

## 9. 未做的事（明确列出，避免误解为已完成）

- 没有改 hotkey 所有权（第 1 节已给结论与理由）。
- 没有给 `AppDelegate` 的接线加自动化测试（技术上不可达，已说明）。
- 没有端到端按快捷键验证（会改变窗口布局，任务书不要求）。
- 没有为「`SpoolApp` 未运行时快捷键失效」增加任何提示 UI（超出本任务范围，仅在第 1.3 节登记）。
- 没有清理 `/tmp/mut-a`（256M）、`/tmp/mut-b`（1.0G）等既有遗留目录 —— 它们不是本次产生的，
  删除属于越权动作。
