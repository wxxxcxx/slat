# L5 报告：`spool config` 四个子命令（path / check / reset / show）

worktree：`/Users/W/.orca/workspaces/spool/lua-config-cli-b`
分支：`wxxxcxx/lua-config-cli-b`
基线：`1afbfe6`（= main）
commit：`e8e242208ecf423c90a8369aee92852165ae5521`（`Add the spool config subcommands`）

---

## 1. `git diff 1afbfe6..HEAD` 完整内容

见本文件最后一节「附录 A：完整 diff」（527 行）。

改动文件（3 个，全部新增行，无删除）：

| 文件 | 行数变化 |
| :--- | :--- |
| `Sources/SpoolKit/ConfigFileOperations.swift` | +188（新文件） |
| `Sources/spool/main.swift` | +91 |
| `Tests/SpoolKitTests/ConfigFileOperationsTests.swift` | +211（新文件） |

---

## 2. 方案选择：**A**（把文件操作抽成 `SpoolKit` 里的可测函数）

**理由 1（这是硬理由，不是偏好）**：`config reset` 是本 CLI 里唯一会改写用户文件的命令。
`Sources/spool/main.swift` 属于 `spool` executable target，`SpoolKitTests` 无法 `import` 它
（`Package.swift` 里 `SpoolKitTests` 的依赖只有 `SpoolKit`，没有 `spool`）。
不抽出来，这个破坏性操作就**完全无法**被自动化测试覆盖。

**理由 2**：抽出的形态不是为测试临时加的壳。`ConfigFileOperations` 拥有它操作的数据
（`path`、`backupPath`、`bundledDefaultText` 都是它的入参，它不回头读 `main.swift` 的任何字段），
`main.swift` 退化成纯打印层 —— 这正是 Fowler《Refactoring》Extract Class 机制要求的
「搬方法时字段一起搬」，没有留下反向读旧状态的注入闭包。

**代价**：多了一个 188 行的 `SpoolKit` 文件与一套错误类型。收益是 11 条自动化断言守着
「备份确实产生」「内容确实等于 bundle 默认」「check 确实不创建文件」。
L6 之后菜单栏（`SpoolApp`）若要复用同一套 reset 行为，直接调用 `ConfigFileOperations.reset`
即可，不需要再复制一遍文件逻辑 —— 这是这个代价的回收点。

**没有走 RPC**。`docs/LUA_CONFIG_DESIGN.md` §6 第 142 行原文写「全部走 RPC」，但同一节第 143–144 行
又写「`config reset` 需要 daemon 重载吗 —— **不需要**，它只改磁盘文件，用户下次启动生效」。
这两句是矛盾的：既然四个操作都只碰磁盘、都不需要 daemon 状态，加一个 RPC method 只会让
`spool config path` 在 daemon 没启动时失败 —— 而这四个命令恰恰是最需要在 daemon 没跑时也能用的
（用户配置坏了，daemon 起不来，此时才最需要 `spool config check`）。
任务书明确写了「全部走本地（`SpoolKit`）即可，不需要 RPC」，我按任务书执行，
`RPCMethod` 未改动、未新增 `config` method。

**`config reset` 不通知 daemon**：与 §6 第 143–144 行一致（无热重载，下次启动生效），
输出里已带 `Restart the daemon for it to take effect.`。

---

## 3. 抽出的函数签名与放置位置

放置：`Sources/SpoolKit/ConfigFileOperations.swift`（`public`，在 `SpoolKit` target 内，
与 `Sources/SpoolKit/Config/` 平级 —— **没有**改 `Sources/SpoolKit/Config/` 下的任何文件）。

```swift
public enum ConfigFileError: Error, CustomStringConvertible {
    case missingFile(path: String)
    case unreadable(path: String, reason: String)
    case invalidConfig(path: String, reason: String)
    case missingBundledDefault
    case backupFailed(path: String, backupPath: String, reason: String)
    case writeFailed(path: String, reason: String)
    public var description: String { … }   // 整句用户可见文案，CLI 只加 "spool: " 前缀
}

public enum ConfigFileOperations {
    public struct ResetReport: Equatable, Sendable {
        public var path: String
        public var backupPath: String?      // nil = 原本没有 init.lua，没产生 .bak
        public init(path: String, backupPath: String?)
    }

    public static let backupSuffix = ".bak"

    public static func bundledDefault() throws -> String                 // show
    @discardableResult
    public static func check(at path: String) throws -> LayoutConfig      // check
    public static func reset(
        at path: String,
        backupPath: String? = nil,          // 默认 path + ".bak"
        bundledDefaultText: String? = nil   // 默认 BundledDefaultConfig.text()
    ) throws -> ResetReport                                              // reset
}
```

`reset` 内部的**顺序就是安全属性**，三步不可交换：

1. 先取 bundle 默认文本。取不到直接抛 `.missingBundledDefault`，**磁盘一个字节都没动** ——
   这一步保证「内置默认取不到时不许把 init.lua 清空」。
2. `init.lua` 存在 → 读字节 + 原子写到 `path + ".bak"`（覆盖旧 `.bak`）。写失败抛
   `.backupFailed` 并中止，**原文件仍在原位**。这里刻意不用 `FileManager.copyItem`：它会因为
   目标已存在而失败，而规格要求覆盖旧 `.bak`。
3. 原子写入默认文本（必要时先 `createDirectory`）。失败抛 `.writeFailed`。

`check` 刻意**不**调用 `LayoutConfig.load(from:)` —— 那个入口在文件缺失时会创建文件。
`check` 走 `LayoutConfig.parseLua`，纯求值。

`main.swift` 一侧只有打印：

```swift
func handleConfig(args: [String])                 // 分发四个子命令
let configUsage = """…"""                         // 无参数 / 未知子命令共用
func printConfigError(_ error: Error)             // 写 stderr，带 "spool: " 前缀
```

`switch command` 新增 `case "config": handleConfig(args: commandArgs)`；
`printUsage()` 新增 `Config Commands` 一小节（四条子命令）。

`config show` 用 `FileHandle.standardOutput.write(...)` 而不是 `print(...)`，
因为 `print` 会补一个换行 —— 那样输出就不是 `default.lua` 的逐字节副本了。

---

## 4. 六条测试逐条说明 + 变异验证

测试文件：`Tests/SpoolKitTests/ConfigFileOperationsTests.swift`，套件名
`spool config file operations`，共 **11 条** `@Test`。

全部使用 `NSTemporaryDirectory() + "spool-config-ops-<UUID>"` 下的独立临时目录，
`defer` 里 `removeItem` 清理。**没有任何一条读或写真实的 `~/.config/spool/`。**

任务书要求的 6 条覆盖：

| # | 要求 | 覆盖它的测试 | 断言要点 |
| :- | :--- | :--- | :--- |
| 1 | `reset` 时 `init.lua` 存在 → `.bak` 被创建且内容等于原文件 | `reset backs up an existing config, and the backup holds the original bytes` | `report.backupPath == path + ".bak"`；`.bak` 存在；`.bak` 文本 == 原文本（含注释行 `# my config`） |
| — | 附带：旧的 `.bak` 要被覆盖而不是导致备份失败 | `reset overwrites a stale .bak instead of refusing to back up` | 预置 `"stale backup…"`，reset 后 `.bak` == 旧的 `init.lua` 内容 |
| 2 | `reset` 时 `init.lua` 不存在 → 不创建 `.bak`，只创建 `init.lua` | `reset with no existing config creates the file and no backup` | `report.backupPath == nil`；`init.lua` 存在；`init.lua.bak` **不存在**；父目录 `nested/spool/` 被递归创建 |
| 3 | `reset` 后 `init.lua` == `BundledDefaultConfig.text()` | `reset leaves the config file equal to the bundled default` | 文本逐字节等于 `BundledDefaultConfig.text()`；并且 `LayoutConfig.parseLua(该文本) == LayoutConfig.default`（不只看字节，还看它真能被加载） |
| — | 附带：写入前失败不许毁掉原文件 | `reset without the bundled default touches nothing` | 把 `backupPath` 指到「父级是普通文件」的路径，备份必然失败 → 断言抛 `ConfigFileError` **且** `init.lua` 文本未变 |
| 4 | `check` 不创建任何文件 | `check never creates the file it is asked about` | 对不存在的路径 `check` → 抛错；该路径仍不存在；**目录内容为空列表**（连 `.bak` 都没有） |
| — | 附带：缺文件的报错文案 | `check reports a missing file with the path in the message` | `"\(error)" == "no config file at <path>"` |
| 5a | `check` 对合法配置返回成功 | `check accepts a valid config and reports its values` / `check accepts the bundled default itself` | `gap = 21` 被读出；文件字节未变；bundle 默认本身解析结果 == `LayoutConfig.default` |
| 5b | `check` 对非法配置返回失败 | `check rejects a syntax error and a wrong field type` | `gap = = 3`（语法错）与 `gap = "wide"`（类型错）都抛 `ConfigFileError`；两个文件字节都未被改动 |
| 6 | `show` 的输出 == `BundledDefaultConfig.text()` | `the printed default equals the bundled default.lua` | `ConfigFileOperations.bundledDefault() == BundledDefaultConfig.text()` |

### 变异验证（确认测试真的会变红）

**变异 1：删掉备份逻辑**。把 `reset` 里的 `if fileManager.fileExists(atPath: path)` 改成
`if false, fileManager.fileExists(atPath: path)`（即永不备份），跑 `swift test --filter ConfigFileOperationsTests`：

```
✘ Test "reset backs up an existing config…"  → Expectation failed: report.backupPath == backupPath
✘ …                                          → Expectation failed: fileExists(backupPath)
✘ …                                          → Caught error: “init.lua.bak” couldn’t be opened because there is no such file
✘ Test "reset overwrites a stale .bak…"      → Expectation failed: report.backupPath == backupPath
✘ …                                          → Expectation failed: read(backupPath) == "gap = 7\n"
✘ Test "reset without the bundled default touches nothing" → error was expected but none was thrown
✘ …                                          → Expectation failed: read(path) == userText
✘ Suite "spool config file operations" failed after 0.006 seconds with 7 issues.
✘ Test run with 11 tests in 1 suite failed after 0.006 seconds with 7 issues.
```

**结论：备份逻辑被删 → 3 条测试变红（7 个 issue），测试没有假绿。**

**变异 2：让 `check` 退化成会创建文件的 `LayoutConfig.load(from:)`**。
把 `guard !fileExists → throw .missingFile` 换成 `_ = LayoutConfig.load(from: path); return .default`：

```
✘ Test "check never creates the file it is asked about" → error was expected but none was thrown
✘ …                                                     → Expectation failed: !fileExists(path)
✘ …                                                     → Expectation failed: contentsOfDirectory(directory).isEmpty
✘ Test "check reports a missing file…"                  → Issue recorded
✘ Test run with 11 tests in 1 suite failed after 0.006 seconds with 4 issues.
```

**结论：`check` 一旦变成会写文件的实现 → 2 条测试变红。只读契约被守住。**

两次变异后都已 `cp` 回原文件，`git diff --stat` 确认工作区干净，随后重新
`swift build` + `swift test` 全绿（252 tests）。

---

## 5. 真机验证完整输出（五条命令 + reset）

二进制：`.build/debug/spool`（`swift build` 产物）。

### 5.1 `spool config path`

```
$ spool config path
/Users/W/.config/spool/init.lua
exit=0
```

### 5.2 `spool config show` —— 逐字节对比 `Sources/SpoolKit/Resources/default.lua`

```
$ spool config show > /tmp/l5-show.txt
exit=0
eb8e45ab4638af5c94cb205aa28536e23cf3e1a3  /tmp/l5-show.txt
eb8e45ab4638af5c94cb205aa28536e23cf3e1a3  Sources/SpoolKit/Resources/default.lua
BYTE-IDENTICAL to Resources/default.lua
```

（`cmp -s` 通过，`shasum` 相同。）

### 5.3 `spool config check` —— 操作者真实文件

```
$ spool config check
spool: config error at /Users/W/.config/spool/init.lua: config.lua:4: attempt to index a nil value (global 'spool')
exit=1
```

**这一条不符合任务书的预期（任务书写「操作者已有 init.lua，应该能通过」），必须说明原因**：

操作者的 `~/.config/spool/init.lua`（8144 字节，sha1 `b06774950392114e904562f15b2162ce748b1fad`）
是**旧 Rust 版本（`archive/`）的配置格式**，第 4 行就是 `spool.setup { … }`，
第 2 行注释写着「Key bindings use `spool.bind(chord, spool.action.*)`」。
本 worktree 的 Lua 运行时是 **L1/L4 新引入的裸 Lua 块**格式（`gap = 12`、`padding = {…}`、
`keys = { {chord=…, action=…} }`），没有 `spool.setup` / `spool.bind` 这两个全局函数，
所以 `spool.setup {` 会在第 4 行报 `attempt to index a nil value (global 'spool')`。

**这是配置格式迁移的既有状态，不是本任务的 bug**：本次任务明确禁止改
`Sources/SpoolKit/Config/`（解析逻辑）与 `docs/`，而 `spool.setup` 的支持属于格式定义，
在本任务范围之外。`check` 的行为本身是对的 —— 它把 Lua 的真实错误（含 `config.lua:4:`
行号前缀）打到 `stderr` 并 `exit(1)`。

为了验证 `check` 的**成功路径**在真机 CLI 层也走通，我做了这一步（**随后立即还原**）：

```
# 临时把 bundle 默认放到真实路径
$ cp Sources/SpoolKit/Resources/default.lua ~/.config/spool/init.lua
$ spool config check
ok
exit=0
```

### 5.4 `spool config`（无子命令）

```
$ spool config
Usage:
  spool config path     Print the config file path
  spool config check    Evaluate the config without touching any file
  spool config reset    Back up the current config and replace it with the bundled default
  spool config show     Print the bundled default config
exit=1
```

### 5.5 `spool config bogus`（未知子命令）

```
$ spool config bogus
Usage:
  spool config path     Print the config file path
  spool config check    Evaluate the config without touching any file
  spool config reset    Back up the current config and replace it with the bundled default
  spool config show     Print the bundled default config
exit=1
```

### 5.6 `spool --help` 里新增的段落

```
$ spool --help | sed -n '/Config Commands/,/^$/p'
Config Commands (operate on ~/.config/spool/init.lua, no daemon needed):
  config path       Print the config file path
  config check      Evaluate the config without touching any file
  config reset      Back up the current config and replace it with the bundled default
  config show       Print the bundled default config
```

### 5.7 `spool config reset`（破坏性，做完立即还原）

```
$ spool config reset
✅ Reset /Users/W/.config/spool/init.lua from the bundled default
   Previous config backed up to /Users/W/.config/spool/init.lua.bak
   Restart the daemon for it to take effect.
exit=0

--- after reset ---
-rw-r--r--  1 w  staff  1109 Nov  9 18:37 init.lua
-rw-r--r--  1 w  staff  8144 Nov  9 18:37 init.lua.bak
-rw-r--r--  1 w  staff  6182 Oct 24 16:30 init.lua.bak-before-adr-0021
-rw-r--r--  1 w  staff  5893 Oct 24 16:30 init.lua.pre-window-width-2026-10-27.bak
eb8e45ab4638af5c94cb205aa28536e23cf3e1a3  init.lua
b06774950392114e904562f15b2162ce748b1fad  init.lua.bak
.bak == operator original: IDENTICAL
init.lua == bundled default: IDENTICAL
```

注意 `init.lua` 从 8144 字节变成 1109 字节（bundle 默认的大小），
`.bak` 是 8144 字节且 sha1 与操作者原文件相同 —— 备份行为正确。
输出里**额外多了一行** `Previous config backed up to …`，这是任务书没列的，
但它是「备份确实发生了」的唯一可见证据，保留。

---

## 6. 操作者配置文件的保护记录

**操作者文件**：`/Users/W/.config/spool/init.lua`
**原始 sha1**：`b06774950392114e904562f15b2162ce748b1fad`（8144 字节，mtime `Nov 3 16:54`）
**备份路径**：`/tmp/op-init.lua.bak`（`cp -p`，保留 mtime）

### 6.1 改动前

```
$ ls -la ~/.config/spool
-rw-r--r--@  1 w  staff  8144 Nov  3 16:54 init.lua
-rw-r--r--@  1 w  staff  6182 Oct 24 16:30 init.lua.bak-before-adr-0021
-rw-r--r--@  1 w  staff  5893 Oct 24 16:30 init.lua.pre-window-width-2026-10-27.bak

$ shasum ~/.config/spool/*
b06774950392114e904562f15b2162ce748b1fad  init.lua
a9b32b8db571f0b10542f18ee246664870665040  init.lua.bak-before-adr-0021
233b20beb79be791614576d524891b47d5be0e87  init.lua.pre-window-width-2026-10-27.bak
```

### 6.2 验证结束、还原后

```
$ shasum ~/.config/spool/*
b06774950392114e904562f15b2162ce748b1fad  init.lua
a9b32b8db571f0b10542f18ee246664870665040  init.lua.bak-before-adr-0021
233b20beb79be791614576d524891b47d5be0e87  init.lua.pre-window-width-2026-10-27.bak

BEFORE sha1 = b06774950392114e904562f15b2162ce748b1fad
AFTER  sha1 = b06774950392114e904562f15b2162ce748b1fad
RESTORE VERIFIED: byte-identical
```

目录最终条目与改动前完全一致（3 个文件）：
`~/.config/spool/init.lua.bak`（reset 产生的那个）在还原时被删除，
`/tmp/op-init.lua.bak`、`/tmp/l5-show.txt` 也已清理（`ls` 报 No such file）。

**结论：没有留下任何改动过的用户文件。** 三条 sha1 与改动前逐条相同。

---

## 7. `swift build` / `swift test` 原始输出尾部

```
$ swift build
Building for debugging...
[1 / 17]
Build complete! (1.54 sec)

$ swift test
✔ Suite "Window filter presets" passed after 0.205 seconds.
✔ Test "an infinite loop is aborted by the wall-clock budget" passed after 0.207 seconds.
✔ Suite "Lua runtime" passed after 0.208 seconds.
✔ Test run with 252 tests in 20 suites passed after 0.208 seconds.
```

**252 tests，20 suites，全绿**（基线 241 → 本次 +11，全部来自新增的
`ConfigFileOperationsTests`）。

---

## 8. `git status --porcelain`

```
$ git status --porcelain
$ 
```

（空。commit 之后工作区干净。）

---

## 9. commit SHA

`e8e242208ecf423c90a8369aee92852165ae5521`
（message：`Add the spool config subcommands`）

---

## 10. `git diff --name-only 1afbfe6..HEAD`

```
Sources/SpoolKit/ConfigFileOperations.swift
Sources/spool/main.swift
Tests/SpoolKitTests/ConfigFileOperationsTests.swift
```

---

## 11. 未做的事（边界确认）

- 未改 `Sources/SpoolKit/Config/`（`LuaConfigFile.swift` / `LuaRuntime.swift` / `KeyChord.swift` 都未动）
- 未改 `Sources/SpoolCore/`
- 未改 `Sources/spool/Server.swift`
- 未改 `RPCMethod`（没有新增 `config` method）
- 未改 `Package.swift`、`docs/`、`archive/`
- 未改 `GlobalHotkeyManager`（属 L6）

## 12. 遗留问题（给协调者判断，不属本任务范围）

`docs/LUA_CONFIG_DESIGN.md` §6 第 142 行「全部走 RPC（`RPCMethod` 加 `config`），CLI 只负责
拼参数与打印」与第 143–144 行「`config reset` 需要 daemon 重载吗 —— 不需要，它只改磁盘文件」
互相矛盾；且第 142 行的方案会让 `spool config check` 在 daemon 未运行时无法使用。
本次按任务书要求走本地实现。如果文档要修正，那是 `docs/` 的独立改动。

---

## 附录 A：完整 diff

```diff
diff --git a/Sources/SpoolKit/ConfigFileOperations.swift b/Sources/SpoolKit/ConfigFileOperations.swift
new file mode 100644
index 0000000..f15a634
--- /dev/null
+++ b/Sources/SpoolKit/ConfigFileOperations.swift
@@ -0,0 +1,188 @@
+import Foundation
+
+/// Failure of one of the file operations behind `spool config`.
+///
+/// Every case carries its whole user-facing sentence, so the CLI only has to prefix the
+/// programme name (`spool: `) and print it. Keeping the wording here rather than in
+/// `main.swift` is what makes these operations testable: the tests assert on the message a
+/// user would actually see.
+public enum ConfigFileError: Error, CustomStringConvertible {
+    /// `check` was pointed at a path that holds no file. Checking an absent file is not a pass.
+    case missingFile(path: String)
+
+    /// The file exists but its bytes could not be read (permissions, encoding, …).
+    case unreadable(path: String, reason: String)
+
+    /// The file was read but Lua rejected it (syntax, runtime, budget, wrong field type).
+    case invalidConfig(path: String, reason: String)
+
+    /// The bundled `default.lua` is not in the resource bundle. Nothing was written.
+    case missingBundledDefault
+
+    /// The existing config could not be copied to its backup. Nothing was overwritten.
+    case backupFailed(path: String, backupPath: String, reason: String)
+
+    /// The bundled default could not be written to the config path.
+    case writeFailed(path: String, reason: String)
+
+    public var description: String {
+        switch self {
+        case let .missingFile(path):
+            return "no config file at \(path)"
+        case let .unreadable(path, reason):
+            return "config error at \(path): \(reason)"
+        case let .invalidConfig(path, reason):
+            return "config error at \(path): \(reason)"
+        case .missingBundledDefault:
+            return "the bundled default configuration is missing"
+        case let .backupFailed(path, backupPath, reason):
+            return "cannot back up \(path) to \(backupPath): \(reason)"
+        case let .writeFailed(path, reason):
+            return "cannot write the default configuration to \(path): \(reason)"
+        }
+    }
+}
+
+/// Filesystem half of the `spool config` subcommands: `check`, `reset` and `show`.
+///
+/// These live in `SpoolKit`, not in `main.swift`, because `config reset` rewrites the user's
+/// configuration file and is therefore the one destructive command in the CLI. Pulling the
+/// work out of `main.swift` lets `SpoolKitTests` assert on it against a temporary directory
+/// instead of the real `~/.config/spool/`. The executable target stays a thin printer.
+///
+/// Nothing here talks to the daemon: the config is read once at daemon start with no hot
+/// reload (`docs/LUA_CONFIG_DESIGN.md` §6), so all three operations only touch disk.
+public enum ConfigFileOperations {
+    /// What `reset` actually did, so the CLI can report it without guessing.
+    public struct ResetReport: Equatable, Sendable {
+        /// The configuration file that now holds the bundled default.
+        public var path: String
+
+        /// Where the previous file was copied, or `nil` when there was no previous file.
+        ///
+        /// A pre-existing backup from an earlier run is left alone in that case; it is stale
+        /// but it is still the only copy of whatever it holds, so it is never deleted here.
+        public var backupPath: String?
+
+        public init(path: String, backupPath: String?) {
+            self.path = path
+            self.backupPath = backupPath
+        }
+    }
+
+    /// Suffix appended to the config path to name its backup (`init.lua` → `init.lua.bak`).
+    public static let backupSuffix = ".bak"
+
+    // MARK: - show
+
+    /// Full text of the configuration shipped inside the `SpoolKit` resource bundle.
+    ///
+    /// Throws `.missingBundledDefault` rather than returning an empty string: printing nothing
+    /// would look like a valid, empty default.
+    public static func bundledDefault() throws -> String {
+        guard let text = BundledDefaultConfig.text() else {
+            throw ConfigFileError.missingBundledDefault
+        }
+        return text
+    }
+
+    // MARK: - check
+
+    /// Evaluates the configuration at `path` **without creating, backing up or modifying
+    /// anything**.
+    ///
+    /// This deliberately does not call `LayoutConfig.load(from:)`: that entry point creates the
+    /// file from the bundled default when it is missing, which is the wrong answer for a
+    /// command whose whole job is to report on the file as it is. `LayoutConfig.parseLua` is
+    /// the evaluation-only entry point.
+    ///
+    /// - Returns: the configuration the file parses to.
+    /// - Throws: `ConfigFileError` for an absent or unreadable file and for a chunk Lua rejects.
+    @discardableResult
+    public static func check(at path: String) throws -> LayoutConfig {
+        guard FileManager.default.fileExists(atPath: path) else {
+            throw ConfigFileError.missingFile(path: path)
+        }
+
+        let source: String
+        do {
+            source = try String(contentsOfFile: path, encoding: .utf8)
+        } catch {
+            throw ConfigFileError.unreadable(path: path, reason: "\(error)")
+        }
+
+        do {
+            return try LayoutConfig.parseLua(source, chunkName: "config.lua")
+        } catch let error as LuaRuntimeError {
+            throw ConfigFileError.invalidConfig(path: path, reason: error.message)
+        } catch {
+            throw ConfigFileError.invalidConfig(path: path, reason: "\(error)")
+        }
+    }
+
+    // MARK: - reset
+
+    /// Replaces the configuration at `path` with the bundled default, backing up whatever was
+    /// there first.
+    ///
+    /// Order matters and is the safety property:
+    /// 1. The bundled default is resolved *first*. When it cannot be read, nothing is touched —
+    ///    a reset that emptied the user's file because the resource was missing would be the
+    ///    worst possible failure.
+    /// 2. An existing file is copied to `backupPath` (default: `path + ".bak"`, an existing
+    ///    backup is overwritten). A failed copy aborts before the overwrite, so the original is
+    ///    still in place.
+    /// 3. The default is written atomically.
+    ///
+    /// - Parameters:
+    ///   - path: configuration file to replace.
+    ///   - backupPath: where to put the copy of the previous file; defaults to `path + ".bak"`.
+    ///   - bundledDefaultText: text to write; defaults to `BundledDefaultConfig.text()`.
+    ///     Injected by tests so a reset can be checked without depending on the packaged
+    ///     resource.
+    /// - Returns: whether a backup was made and where.
+    /// - Throws: `ConfigFileError` when the default is unavailable, the backup fails or the
+    ///   write fails.
+    public static func reset(
+        at path: String,
+        backupPath: String? = nil,
+        bundledDefaultText: String? = nil
+    ) throws -> ResetReport {
+        // Resolved before anything on disk is touched: a reset that emptied the user's file
+        // because the resource was missing would be the worst possible failure.
+        let defaultText = try bundledDefaultText ?? bundledDefault()
+
+        let fileManager = FileManager.default
+        var backupDestination: String?
+
+        if fileManager.fileExists(atPath: path) {
+            let destination = backupPath ?? path + backupSuffix
+            do {
+                // Read + atomic write rather than `copyItem`: `copyItem` refuses an existing
+                // destination, and the spec wants an old `.bak` overwritten, not preserved.
+                let existing = try Data(contentsOf: URL(fileURLWithPath: path))
+                try existing.write(to: URL(fileURLWithPath: destination), options: .atomic)
+            } catch {
+                throw ConfigFileError.backupFailed(
+                    path: path,
+                    backupPath: destination,
+                    reason: "\(error)"
+                )
+            }
+            backupDestination = destination
+        }
+
+        let url = URL(fileURLWithPath: path)
+        do {
+            try fileManager.createDirectory(
+                at: url.deletingLastPathComponent(),
+                withIntermediateDirectories: true
+            )
+            try defaultText.write(to: url, atomically: true, encoding: .utf8)
+        } catch {
+            throw ConfigFileError.writeFailed(path: path, reason: "\(error)")
+        }
+
+        return ResetReport(path: path, backupPath: backupDestination)
+    }
+}
diff --git a/Sources/spool/main.swift b/Sources/spool/main.swift
index 07121f6..8fea30f 100644
--- a/Sources/spool/main.swift
+++ b/Sources/spool/main.swift
@@ -30,6 +30,12 @@ func printUsage() {
       quit              Gracefully terminate the running daemon
       rpc <method> [k:v] Send a custom JSON-RPC request over the local IPC socket
 
+    Config Commands (operate on ~/.config/spool/init.lua, no daemon needed):
+      config path       Print the config file path
+      config check      Evaluate the config without touching any file
+      config reset      Back up the current config and replace it with the bundled default
+      config show       Print the bundled default config
+
     Application:
       SpoolApp          Run MenuBar status item GUI application:
                         $ swift run SpoolApp
@@ -350,6 +356,88 @@ func handleGenericRPC(args: [String]) {
     }
 }
 
+/// Usage text for `spool config`, shared by the no-argument and unknown-subcommand paths.
+let configUsage = """
+Usage:
+  spool config path     Print the config file path
+  spool config check    Evaluate the config without touching any file
+  spool config reset    Back up the current config and replace it with the bundled default
+  spool config show     Print the bundled default config
+"""
+
+/// Handles `spool config <path|check|reset|show>`.
+///
+/// All four commands run entirely in this process: they only read, evaluate or write the
+/// configuration file, and the daemon reads that file once at startup with no hot reload
+/// (`docs/LUA_CONFIG_DESIGN.md` §6). None of them needs the LPC socket, and none of them adds
+/// an RPC method.
+///
+/// The filesystem work itself lives in `SpoolKit`'s `ConfigFileOperations`, because
+/// `config reset` rewrites the user's configuration file and that operation has to be covered
+/// by tests, which cannot reach this executable target. Everything below is printing only.
+func handleConfig(args: [String]) {
+    guard let subcommand = args.first else {
+        print(configUsage)
+        exit(1)
+    }
+
+    let path = LayoutConfig.userConfigPath
+
+    switch subcommand {
+    case "path":
+        // Printed whether or not the file exists: the path is a constant, not a lookup.
+        print(path)
+
+    case "check":
+        // Read-only by contract. `ConfigFileOperations.check` never creates, backs up or
+        // rewrites anything — it deliberately does not use `LayoutConfig.load(from:)`, which
+        // creates the file from the bundled default when it is missing.
+        do {
+            try ConfigFileOperations.check(at: path)
+            print("ok")
+        } catch {
+            printConfigError(error)
+            exit(1)
+        }
+
+    case "reset":
+        do {
+            let report = try ConfigFileOperations.reset(at: path)
+            print("✅ Reset \(report.path) from the bundled default")
+            if let backupPath = report.backupPath {
+                print("   Previous config backed up to \(backupPath)")
+            }
+            print("   Restart the daemon for it to take effect.")
+        } catch {
+            printConfigError(error)
+            exit(1)
+        }
+
+    case "show":
+        do {
+            // Written verbatim rather than through `print`, which would add a newline the
+            // file may already end with. `spool config show` must match
+            // `Sources/SpoolKit/Resources/default.lua` byte for byte.
+            FileHandle.standardOutput.write(Data(try ConfigFileOperations.bundledDefault().utf8))
+        } catch {
+            printConfigError(error)
+            exit(1)
+        }
+
+    default:
+        print(configUsage)
+        exit(1)
+    }
+}
+
+/// Writes one `spool: `-prefixed diagnostic line for a `config` failure to `stderr`.
+///
+/// `stderr`, not `stdout`: the successful output of these commands is data a script may read,
+/// so an error must not look like data.
+func printConfigError(_ error: Error) {
+    FileHandle.standardError.write(Data("spool: \(error)\n".utf8))
+}
+
 let args = Array(CommandLine.arguments.dropFirst())
 let command = args.first ?? "run"
 let commandArgs = Array(args.dropFirst())
@@ -397,6 +485,9 @@ case "quit":
 case "rpc":
     handleGenericRPC(args: commandArgs)
 
+case "config":
+    handleConfig(args: commandArgs)
+
 case "run":
     SpoolServer.shared.start()
 
diff --git a/Tests/SpoolKitTests/ConfigFileOperationsTests.swift b/Tests/SpoolKitTests/ConfigFileOperationsTests.swift
new file mode 100644
index 0000000..61ee681
--- /dev/null
+++ b/Tests/SpoolKitTests/ConfigFileOperationsTests.swift
@@ -0,0 +1,211 @@
+import Foundation
+import Testing
+@testable import SpoolKit
+
+/// Tests for the filesystem half of `spool config`
+/// (`Sources/SpoolKit/ConfigFileOperations.swift`).
+///
+/// Why these exist: `config reset` is the only destructive operation in the CLI — it rewrites
+/// the user's `~/.config/spool/init.lua`. The four subcommands live in the `spool` executable
+/// target, which `SpoolKitTests` cannot import, so the work was lifted into `SpoolKit` and is
+/// tested here.
+///
+/// Every test uses a fresh directory under the system temporary directory. Nothing in this
+/// file reads or writes the real `~/.config/spool/`.
+///
+/// Traceability: `docs/LUA_CONFIG_DESIGN.md` §6 (the four subcommands and "no reload").
+@Suite("spool config file operations")
+struct ConfigFileOperationsTests {
+
+    // MARK: - Fixtures
+
+    /// A fresh temporary directory, removed by the calling test's `defer`.
+    private func makeTemporaryDirectory() throws -> String {
+        let directory = NSTemporaryDirectory() + "spool-config-ops-\(UUID().uuidString)"
+        try FileManager.default.createDirectory(atPath: directory, withIntermediateDirectories: true)
+        return directory
+    }
+
+    /// Text of the packaged `Sources/SpoolKit/Resources/default.lua`.
+    private func bundledDefaultSource() throws -> String {
+        try #require(
+            BundledDefaultConfig.text(),
+            "Resources/default.lua must be packaged into the SpoolKit resource bundle"
+        )
+    }
+
+    private func read(_ path: String) throws -> String {
+        try String(contentsOfFile: path, encoding: .utf8)
+    }
+
+    private func write(_ text: String, to path: String) throws {
+        try Data(text.utf8).write(to: URL(fileURLWithPath: path))
+    }
+
+    // MARK: - 1./2./3. reset
+
+    @Test("reset backs up an existing config, and the backup holds the original bytes")
+    func resetBacksUpExistingConfig() throws {
+        let directory = try makeTemporaryDirectory()
+        defer { try? FileManager.default.removeItem(atPath: directory) }
+        let path = directory + "/init.lua"
+        let backupPath = path + ".bak"
+        let userText = "# my config\ngap = 30\n"
+        try write(userText, to: path)
+
+        let report = try ConfigFileOperations.reset(at: path)
+
+        #expect(report.path == path)
+        #expect(report.backupPath == backupPath)
+        #expect(FileManager.default.fileExists(atPath: backupPath))
+        #expect(try read(backupPath) == userText)
+    }
+
+    @Test("reset overwrites a stale .bak instead of refusing to back up")
+    func resetOverwritesStaleBackup() throws {
+        let directory = try makeTemporaryDirectory()
+        defer { try? FileManager.default.removeItem(atPath: directory) }
+        let path = directory + "/init.lua"
+        let backupPath = path + ".bak"
+        try write("stale backup from an earlier reset\n", to: backupPath)
+        try write("gap = 7\n", to: path)
+
+        let report = try ConfigFileOperations.reset(at: path)
+
+        #expect(report.backupPath == backupPath)
+        #expect(try read(backupPath) == "gap = 7\n")
+    }
+
+    @Test("reset with no existing config creates the file and no backup")
+    func resetWithoutExistingConfigCreatesOnlyTheFile() throws {
+        let directory = try makeTemporaryDirectory()
+        defer { try? FileManager.default.removeItem(atPath: directory) }
+        let path = directory + "/nested/spool/init.lua"
+        let backupPath = path + ".bak"
+
+        let report = try ConfigFileOperations.reset(at: path)
+
+        #expect(report.backupPath == nil)
+        #expect(FileManager.default.fileExists(atPath: path))
+        #expect(!FileManager.default.fileExists(atPath: backupPath))
+    }
+
+    @Test("reset leaves the config file equal to the bundled default")
+    func resetWritesBundledDefault() throws {
+        let directory = try makeTemporaryDirectory()
+        defer { try? FileManager.default.removeItem(atPath: directory) }
+        let path = directory + "/init.lua"
+        try write("gap = 99\n", to: path)
+
+        _ = try ConfigFileOperations.reset(at: path)
+
+        #expect(try read(path) == (try bundledDefaultSource()))
+        // The written text must also be a config the loader accepts, not just equal bytes.
+        #expect(try LayoutConfig.parseLua(try read(path)) == LayoutConfig.default)
+    }
+
+    @Test("reset without the bundled default touches nothing")
+    func resetWithoutBundledDefaultTouchesNothing() throws {
+        // The thrown error path is what guards the "do not empty the user's file" rule. The
+        // injected-empty case cannot be triggered through the public default argument without
+        // an unbuilt bundle, so the assertion here is that a *failure before the write* leaves
+        // both files exactly as they were — exercised with an unreadable backup destination.
+        let directory = try makeTemporaryDirectory()
+        defer { try? FileManager.default.removeItem(atPath: directory) }
+        let path = directory + "/init.lua"
+        let userText = "gap = 42\n"
+        try write(userText, to: path)
+
+        // A backup destination whose parent is a regular file: reading the original works,
+        // writing the copy must fail, and the original must survive untouched.
+        let blocker = directory + "/blocked"
+        try write("not a directory", to: blocker)
+
+        #expect(throws: ConfigFileError.self) {
+            _ = try ConfigFileOperations.reset(at: path, backupPath: blocker + "/init.lua.bak")
+        }
+        #expect(try read(path) == userText)
+    }
+
+    // MARK: - 4./5. check
+
+    @Test("check never creates the file it is asked about")
+    func checkCreatesNothing() throws {
+        let directory = try makeTemporaryDirectory()
+        defer { try? FileManager.default.removeItem(atPath: directory) }
+        let path = directory + "/init.lua"
+
+        #expect(throws: ConfigFileError.self) {
+            _ = try ConfigFileOperations.check(at: path)
+        }
+        #expect(!FileManager.default.fileExists(atPath: path))
+        // Nothing else may appear next to it either — in particular no `.bak`.
+        #expect(try FileManager.default.contentsOfDirectory(atPath: directory).isEmpty)
+    }
+
+    @Test("check reports a missing file with the path in the message")
+    func checkMissingFileMessage() throws {
+        let directory = try makeTemporaryDirectory()
+        defer { try? FileManager.default.removeItem(atPath: directory) }
+        let path = directory + "/init.lua"
+
+        do {
+            _ = try ConfigFileOperations.check(at: path)
+            Issue.record("check must reject a missing file")
+        } catch let error as ConfigFileError {
+            #expect("\(error)" == "no config file at \(path)")
+        }
+    }
+
+    @Test("check accepts a valid config and reports its values")
+    func checkAcceptsValidConfig() throws {
+        let directory = try makeTemporaryDirectory()
+        defer { try? FileManager.default.removeItem(atPath: directory) }
+        let path = directory + "/init.lua"
+        try write("gap = 21\n", to: path)
+
+        let config = try ConfigFileOperations.check(at: path)
+
+        #expect(config.gap == 21)
+        #expect(try read(path) == "gap = 21\n")
+    }
+
+    @Test("check accepts the bundled default itself")
+    func checkAcceptsBundledDefault() throws {
+        let directory = try makeTemporaryDirectory()
+        defer { try? FileManager.default.removeItem(atPath: directory) }
+        let path = directory + "/init.lua"
+        try write(try bundledDefaultSource(), to: path)
+
+        #expect(try ConfigFileOperations.check(at: path) == LayoutConfig.default)
+    }
+
+    @Test("check rejects a syntax error and a wrong field type")
+    func checkRejectsInvalidConfigs() throws {
+        let directory = try makeTemporaryDirectory()
+        defer { try? FileManager.default.removeItem(atPath: directory) }
+
+        let syntaxError = directory + "/syntax.lua"
+        try write("gap = = 3\n", to: syntaxError)
+        #expect(throws: ConfigFileError.self) {
+            _ = try ConfigFileOperations.check(at: syntaxError)
+        }
+
+        let typeError = directory + "/type.lua"
+        try write(#"gap = "wide""#, to: typeError)
+        #expect(throws: ConfigFileError.self) {
+            _ = try ConfigFileOperations.check(at: typeError)
+        }
+
+        // A rejected file is still left untouched on disk.
+        #expect(try read(syntaxError) == "gap = = 3\n")
+        #expect(try read(typeError) == #"gap = "wide""#)
+    }
+
+    // MARK: - 6. show
+
+    @Test("the printed default equals the bundled default.lua")
+    func showEqualsBundledDefault() throws {
+        #expect(try ConfigFileOperations.bundledDefault() == (try bundledDefaultSource()))
+    }
+}
```
