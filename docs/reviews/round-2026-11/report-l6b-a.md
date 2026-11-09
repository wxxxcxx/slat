# L6b 任务报告：把配置里的 `keys` 接线到 `AppDelegate`

## 1. 谁拥有 tap，改不改

### 核实分析
- 全局代码检查（`git grep "CGEventTap"` 与 `git grep "GlobalHotkeyManager"`）确认：
  - `spool`（daemon 核心进程，`Sources/spool/`）完全不涉及快捷键与 `CGEventTap`，没有任何事件监听代码。
  - `SpoolApp`（菜单栏进程，`Sources/SpoolApp/`）是唯一调用 `GlobalHotkeyManager.shared.start()` 并在 macOS 上创建 `CGEventTap` 的进程。
- 架构分发：
  - `SpoolApp` 捕获快捷键动作后，统一通过 `callDaemonOrCoordinator` 分发：若外部 daemon 在运行（通过 `/tmp/spool.sock`），则走 IPC/RPC 发送给 daemon；若 daemon 未启动，则直接派发给本地 `TilingCoordinator` 执行。

### 结论
- **所有权明确由 `SpoolApp` 拥有，保持现状，不修改**。
- 理由：
  1. `CGEventTap` 属于全局事件拦截。若 daemon 与菜单栏同时安装 tap，用户按键会触发两次（例如焦点向左跳两次）或产生按键冲突。
  2. 菜单栏本身即为用户交互的前台入口，通过 `callDaemonOrCoordinator` 已经优雅解耦了 daemon 存在与不存在两种生命周期。
  3. 保持现状无需增加复杂的跨进程 tap 选举或锁协议，风险最低，逻辑最统一。

---

## 2. `LayoutConfig.load()` 在 `AppDelegate` 中的调用情况

### grep 结果
```sh
$ git grep -n "LayoutConfig.load" Sources/SpoolApp/
Sources/SpoolApp/AppDelegate.swift:28:        let config = LayoutConfig.load()
```

### 说明
- 在修改前，`LayoutConfig.load()` 仅在 `AppDelegate.swift:35` 的 `else` 分支（本地 coordinator 启动）被调用一次；但若外部 daemon 存在，`coordinator` 不初始化，配置完全未被加载，导致热键无法获取 `keyBindings`。
- 修改后，在 `applicationDidFinishLaunching` 起始处统一定义 `let config = LayoutConfig.load()`，仅调用 **1 次**：
  - 本地 coordinator 复用该 `config`（`TilingCoordinator(config: config)`）。
  - 全局快捷键复用其绑定字段（`setupGlobalHotkeys(bindings: config.keyBindings)`）。
- **完全没有重复加载**：既避免了重复启动 `LuaRuntime`，也避免了对 `~/.config/spool/config.json` 重复输出 legacy 迁移提示。

---

## 3. 接线 diff

```diff
diff --git a/Sources/SpoolApp/AppDelegate.swift b/Sources/SpoolApp/AppDelegate.swift
index 0c0673f..ba84099 100644
--- a/Sources/SpoolApp/AppDelegate.swift
+++ b/Sources/SpoolApp/AppDelegate.swift
@@ -25,6 +25,8 @@ public final class AppDelegate: NSObject, NSApplicationDelegate {
             SpoolKit.requestAccessibilityPermission()
         }
 
+        let config = LayoutConfig.load()
+
         // 2. Check if external `spool` core daemon is already running via LPC
         if IPCClient.isDaemonRunning() {
             print("🔗 Connected to existing Spool core daemon via LPC (/tmp/spool.sock)")
@@ -32,7 +34,7 @@ public final class AppDelegate: NSObject, NSApplicationDelegate {
         } else {
             print("🌲 No external daemon found; running local Spool TilingCoordinator...")
             // Read ~/.config/spool/config.json once at startup; no hot reload.
-            let coord = TilingCoordinator(config: LayoutConfig.load())
+            let coord = TilingCoordinator(config: config)
             self.coordinator = coord
             coord.start()
         }
@@ -41,7 +43,7 @@ public final class AppDelegate: NSObject, NSApplicationDelegate {
         setupStatusItem()
 
         // 4. Setup System-Wide Global Hotkeys (CGEventTap)
-        setupGlobalHotkeys()
+        setupGlobalHotkeys(bindings: config.keyBindings)
     }
 
     public func applicationWillTerminate(_ notification: Notification) {
@@ -285,7 +287,7 @@ public final class AppDelegate: NSObject, NSApplicationDelegate {
         }
     }
 
-    private func setupGlobalHotkeys() {
+    private func setupGlobalHotkeys(bindings: [KeyBinding]) {
         let hotkeys = GlobalHotkeyManager.shared
         hotkeys.onAction = { [weak self] action in
             guard let self = self else { return }
@@ -324,6 +326,7 @@ public final class AppDelegate: NSObject, NSApplicationDelegate {
                 self.quitApp()
             }
         }
+        hotkeys.setBindings(bindings)
         hotkeys.start()
     }
 }
```

---

## 4. 真机验证实际输出

遵守 `/tmp/spool-realcheck.lock` 锁机制，通过 pty 运行 `.build/debug/SpoolApp` 捕获启动日志并正常退出，未更改用户 `~/.config/spool/init.lua`。

实际启动输出：
```
🚀 SpoolApp started (Swift + i3wm Refactored)
🌲 No external daemon found; running local Spool TilingCoordinator...
⌨️ Global hotkeys activated: alt+cmd+r (retile), alt+cmd+h (focusLeft), alt+cmd+l (focusRight), alt+cmd+k (focusUp), alt+cmd+j (focusDown), alt+cmd+p (focusParent), alt+cmd+c (focusChild), alt+cmd+t (toggleTiling), alt+cmd+f (focusFloating), alt+cmd+g (focusTiling), alt+cmd+v (toggleFloating), alt+cmd+q (quit)
```
确认：
- `GlobalHotkeyManager` 成功加载并激活全部 **12** 条按键绑定。
- 无重复加载配置日志。

---

## 5. `swift build` + `swift test` 输出尾部

```
Building for debugging...
[2 / 19]
Build complete! (0.37 sec)
✔ Test "snapshot proxy: a changed aspect ratio or capture size applies" passed after 0.198 seconds.
✔ Test "first pass always applies: an empty record never skips" passed after 0.198 seconds.
✔ Test "a changed normal frame applies" passed after 0.198 seconds.
✔ Test "snapshot proxy: same proxyRect but a different offscreenRect applies" passed after 0.198 seconds.
✔ Test "ManagedWindows excludes windows belonging to Spool's own process" passed after 0.198 seconds.
✔ Test "second identical snapshot-proxy pass is skipped" passed after 0.198 seconds.
✔ Suite "Window filter presets" passed after 0.201 seconds.
✔ Test "setBindings installs the parsed bindings and an empty list clears them" passed after 0.198 seconds.
✔ Test "re-recording overwrites the previous effect" passed after 0.198 seconds.
✔ Test "snapshot proxy: a changed proxyRect applies" passed after 0.198 seconds.
✔ Test "blurSnapshotProxy -> iconOnlyProxy applies" passed after 0.198 seconds.
✔ Test "an unreadable live frame is not evidence that the window is in place" passed after 0.198 seconds.
✔ Test "visible window resized by its application is re-applied" passed after 0.198 seconds.
✔ Test "second identical icon-proxy pass is skipped" passed after 0.196 seconds.
✔ Test "icon proxy: same proxyRect but a different offscreenRect applies" passed after 0.194 seconds.
✔ Test "second identical normal pass is skipped" passed after 0.198 seconds.
✔ Test "dropping a proxy, hiding all proxies and discarding all proxies drop the records" passed after 0.198 seconds.
✔ Test "a changed normal size applies" passed after 0.196 seconds.
✔ Suite "Configured key bindings" passed after 0.201 seconds.
✔ Suite "Layout pass skips unchanged windows" passed after 0.201 seconds.
✔ Test "an infinite loop is aborted by the wall-clock budget" passed after 0.208 seconds.
✔ Suite "Lua runtime" passed after 0.209 seconds.
✔ Test "WindowFacts reads the three fields classification uses" passed after 3.058 seconds.
✔ Suite "Floating window classification" passed after 3.059 seconds.
✔ Test run with 295 tests in 22 suites passed after 3.059 seconds.
```

---

## 6. `git status --porcelain`

```sh
$ git status --porcelain
(empty)
```

---

## 7. Commit SHA

`9064af6da8bd824af25482c7a63020985843e6ed`

Commit message: `Wire the configured keys into the menu bar hotkeys`

---

## 8. `git diff --name-only <base>..HEAD`

Base: `9ca39d7d5b1a4655c05ebf5b56938f78741931a6`

```sh
$ git diff --name-only 9ca39d7d5b1a4655c05ebf5b56938f78741931a6..HEAD
Sources/SpoolApp/AppDelegate.swift
```
