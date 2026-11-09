# L5 胜出方案 B 特性回灌报告

## 1. 三点回灌执行情况

### 2.1 bundleSource 闭包注入（堵住 M3 测试盲区）- 已完成
- **实现位置**：`Sources/SpoolKit/ConfigFileOperations.swift`
- **实现详情**：
  - 将 `ConfigFileOperations.bundledDefault(bundleSource:)` 签名增加 `bundleSource: () -> String? = BundledDefaultConfig.text`。
  - 将 `ConfigFileOperations.reset(at:backupPath:bundleSource:)` 签名从 `bundledDefaultText: String? = nil` 重构为 `bundleSource: () -> String? = BundledDefaultConfig.text`。
  - 内部第一行通过 `let defaultText = try bundledDefault(bundleSource: bundleSource)` 在触碰任何磁盘文件之前完成默认配置求值。若 bundleSource 返回 nil，立即抛出 `ConfigFileError.missingBundledDefault`，不执行备份，不写入文件。
- **测试补充**：
  - 在 `Tests/SpoolKitTests/ConfigFileOperationsTests.swift` 中新增测试 `@Test("reset when bundled default is missing throws and leaves config untouched")`，验证传入 `{ nil }` 时抛出 `ConfigFileError.missingBundledDefault`，且原有文件内容保持不变，不产生 `.bak`。
  - 在 `showEqualsBundledDefault` 中补充了针对 `bundledDefault(bundleSource: { nil })` 的抛错断言。

### 2.2 严格参数数量校验 - 已完成
- **实现位置**：`Sources/spool/main.swift`
- **实现详情**：
  - 将 `handleConfig(args:)` 入口防护从 `guard let subcommand = args.first else` 改为 `guard let subcommand = args.first, args.count == 1 else`。
  - 任何携带额外参数的调用（如 `spool config path extra`）均会打印 usage 语法说明并以 exit code 1 退出。

### 2.3 ConfigFileOperations.userConfigPath 门面属性 - 已完成
- **实现位置**：`Sources/SpoolKit/ConfigFileOperations.swift` 与 `Sources/spool/main.swift`
- **实现详情**：
  - 在 `ConfigFileOperations` 暴露 `public static var userConfigPath: String { LayoutConfig.userConfigPath }` 门面属性。
  - `Sources/spool/main.swift` 中的 `handleConfig` 统一改用 `ConfigFileOperations.userConfigPath`，不再跨层直接感知 `LayoutConfig`。
  - 在 `Tests/SpoolKitTests/ConfigFileOperationsTests.swift` 补充了 `@Test("userConfigPath forwards LayoutConfig.userConfigPath")`。

---

## 2. 签名改动前后对比（reset）

### 改动前（B 原版 e8e2422）
```swift
public static func reset(
    at path: String,
    backupPath: String? = nil,
    bundledDefaultText: String? = nil
) throws -> ResetReport
```

### 改动后（回灌后 0992841）
```swift
public static func reset(
    at path: String,
    backupPath: String? = nil,
    bundleSource: () -> String? = BundledDefaultConfig.text
) throws -> ResetReport
```

---

## 3. 三组变异测试结果

| 变异编号 | 变异操作 | 预期 | 实测结果（变红测试） |
| :--- | :--- | :--- | :--- |
| **M3** | `reset` 在 `bundleSource()` 返回 nil 时仍写空内容（`(try? bundledDefault(bundleSource: bundleSource)) ?? ""`） | 新加测试变红 | **变红（1 条挂掉，3 处断言失败）**：<br>• `reset when bundled default is missing throws and leaves config untouched`<br>  - Expectation failed: an error was expected but none was thrown<br>  - Expectation failed: try read(path) == userText<br>  - Expectation failed: !FileManager.default.fileExists(atPath: backupPath) |
| **M1** | 让 `check` 走 `LayoutConfig.load(from: path)`（缺文件会自动创建并回退默认） | 已有测试变红 | **变红（3 条挂掉，6 处断言失败）**：<br>1. `check rejects a syntax error and a wrong field type`<br>2. `check never creates the file it is asked about`<br>3. `check reports a missing file with the path in the message` |
| **M2** | 删掉 `reset` 中的备份写入逻辑（不写 `.bak`） | 已有测试变红 | **变红（3 条挂掉，5 处断言失败）**：<br>1. `reset backs up an existing config, and the backup holds the original bytes`<br>2. `reset overwrites a stale .bak instead of refusing to back up`<br>3. `reset without the bundled default touches nothing` |

---

## 4. 真机只读命令完整输出

### 命令 1: `spool config path`
```text
$ .build/debug/spool config path
/Users/W/.config/spool/init.lua
(exit code: 0)
```

### 命令 2: `spool config show`
```lua
$ .build/debug/spool config show
-- Spool configuration.
-- Every field is optional; anything you omit keeps the built-in default.

padding = { top = 12, bottom = 12, left = 12, right = 12 }
gap = 12
offscreenCorner = "bottomRight"
iconOnlyThreshold = { width = 200, height = 150 }
snapshotRefreshIntervalMs = 500
minContainerSize = { width = 80, height = 80 }
windowCornerRadius = 10
focusWrapping = "off"

-- Keybindings. Change the chords, or delete an entry to drop that binding.
-- Set keys = {} to have no global hotkeys at all.
keys = {
  { chord = "cmd+alt+r", action = "retile" },
  { chord = "cmd+alt+h", action = "focusLeft" },
  { chord = "cmd+alt+l", action = "focusRight" },
  { chord = "cmd+alt+k", action = "focusUp" },
  { chord = "cmd+alt+j", action = "focusDown" },
  { chord = "cmd+alt+p", action = "focusParent" },
  { chord = "cmd+alt+c", action = "focusChild" },
  { chord = "cmd+alt+t", action = "toggleTiling" },
  { chord = "cmd+alt+f", action = "focusFloating" },
  { chord = "cmd+alt+g", action = "focusTiling" },
  { chord = "cmd+alt+v", action = "toggleFloating" },
  { chord = "cmd+alt+q", action = "quit" },
}
(exit code: 0)
```
*注：与 `Sources/SpoolKit/Resources/default.lua` 逐字节比对（`diff`），完全一致。*

### 命令 3: `spool config check`
```text
$ .build/debug/spool config check
ok
(exit code: 0)
```

### 命令 4: `spool config`
```text
$ .build/debug/spool config
Usage:
  spool config path     Print the config file path
  spool config check    Evaluate the config without touching any file
  spool config reset    Back up the current config and replace it with the bundled default
  spool config show     Print the bundled default config
(exit code: 1)
```

### 命令 5: `spool config bogus`
```text
$ .build/debug/spool config bogus
Usage:
  spool config path     Print the config file path
  spool config check    Evaluate the config without touching any file
  spool config reset    Back up the current config and replace it with the bundled default
  spool config show     Print the bundled default config
(exit code: 1)
```

### 命令 6: `spool config path extra`（回灌 2.2 验证）
```text
$ .build/debug/spool config path extra
Usage:
  spool config path     Print the config file path
  spool config check    Evaluate the config without touching any file
  spool config reset    Back up the current config and replace it with the bundled default
  spool config show     Print the bundled default config
(exit code: 1)
```

---

## 5. swift build + swift test 输出尾部

```text
✔ Test "Window enumerator queries unified Window list" passed after 0.199 seconds.
✔ Test "SpoolKit top-level facade with unified Window" passed after 0.199 seconds.
✔ Suite "SpoolKit Unified Window Model Tests" passed after 0.200 seconds.
✔ Test "the wider enumeration still applies the size floor" passed after 0.200 seconds.
✔ Test "the wider enumeration never returns a window the narrow one lacks" passed after 0.200 seconds.
✔ Suite "Window filter presets" passed after 0.201 seconds.
✔ Test "an infinite loop is aborted by the wall-clock budget" passed after 0.209 seconds.
✔ Suite "Lua runtime" passed after 0.210 seconds.
✔ Test run with 254 tests in 20 suites passed after 0.210 seconds.
```

---

## 6. git status --porcelain

```text
(empty)
```

---

## 7. Commit SHA

```text
099284157dde61666e92f34357c9dcb6e0f4adae
```

---

## 8. git diff --name-only e8e2422..HEAD

```text
Sources/SpoolKit/ConfigFileOperations.swift
Sources/spool/main.swift
Tests/SpoolKitTests/ConfigFileOperationsTests.swift
```

---

## 9. 确认操作者配置未被改动

- **任务开始前**：
  ```text
  33e86608846e39f1de76cfad3be3ea34a36945aa  /Users/W/.config/spool/init.lua
  -rw-r--r--@ 1 w  staff  2380 Nov  9 19:20 /Users/W/.config/spool/init.lua
  ```
- **任务完成后**：
  ```text
  33e86608846e39f1de76cfad3be3ea34a36945aa  /Users/W/.config/spool/init.lua
  -rw-r--r--@ 1 w  staff  2380 Nov  9 19:20 /Users/W/.config/spool/init.lua
  ```
- **结论**：文件校验和与大小完全一致，未发生任何篡改或修改。
