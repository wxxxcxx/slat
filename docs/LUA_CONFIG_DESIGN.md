# Lua 配置改造：完整设计（协调者据操作者答复定稿）

操作者 2026-11-08 已确认下列四点，其余细节由本文档定稿。后续任务书按此执行。

## 1. 操作者原话（不可改写的判据）

| 编号 | 原话 | 落实 |
| :--- | :--- | :--- |
| A | `~/.config/spool/init.lua` | 配置路径就是这个，不再是 `config.json` |
| B | 重置命令：可以 | `spool config reset`，覆盖前备份 `init.lua.bak` |
| C1 | 默认不要有默认快捷键，但 `keys = {}` 不要用空表，里面只留默认的键位配置，用户可以直接更改 | `Sources/SpoolKit/Resources/default.lua` 里写出当前 12 个键位（`⌥⌘R` 等），用户改数值而不是从空白开始 |
| D | 整份退回默认。配置应该有超时时间。循环的话应该直接杀掉，然后用默认配置 | 求值设 instruction 上限 + 墙钟上限，任一触发即中止，整份回退内置默认 |

## 2. 文件与路径

| 项 | 路径 |
| :--- | :--- |
| 内置默认配置（随工程，编译进资源包） | `Sources/SpoolKit/Resources/default.lua` |
| 用户配置 | `~/.config/spool/init.lua` |
| 备份（`reset` 时产生） | `~/.config/spool/init.lua.bak` |

**启动行为**：
- `init.lua` 不存在 → 从资源包复制 `default.lua` 到 `init.lua`，然后正常加载
- `init.lua` 存在 → **不动它**，直接加载

## 3. 默认配置的内容（`Sources/SpoolKit/Resources/default.lua`）

这个文件只存在这一份，位于 `SpoolKit` target 目录内，由 `Package.swift` 的
`resources: [.copy("Resources/default.lua")]` 编进资源包（bundle 内路径为根级 `default.lua`，
无 `config/` 前缀）。不放在仓库根目录，是为了避免 `.copy()` 把目录里其它东西
（临时文件、备份、密钥）一起打进产物。

```lua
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
```

这 12 个键位与当前硬编码的 `GlobalHotkeyManager.mapKeyCodeToAction`（`Sources/SpoolCore/GlobalHotkeyManager.swift:118-133`）
完全一致，所以升级后行为不变 —— 但用户能改。

## 4. 求值安全（操作者 D 的落实）

`LuaRuntime` 必须支持：

| 参数 | 建议默认 | 作用 |
| :--- | :--- | :--- |
| `instructionLimit` | `2_000_000` | 指令数上限，抓 `while true do end` |
| `timeout` | `2.0` 秒 | 墙钟上限，抓 C 函数里的长阻塞 |

两者**哪个先到就中止**，中止后整份回退内置默认，并在 `stderr` 打一行说明。

实现用 `lua_sethook(L, hook, LUA_MASKCOUNT, count)`，hook 里 `luaL_error`。


## 4bis. 已知沙箱缺口（L1 实测，L3 开工前必须先定夺）

`LuaRuntime` 的预算中止用的是一条 `LUA_MASKCOUNT` debug hook，预算耗尽时 `luaL_error` 抛一个**普通 Lua error**。
普通 error 可以被 `pcall` / `xpcall` 捕获，于是：

```lua
while true do pcall(function() while true do end end) end
```

**不会中止，永远不返回。** 指令预算与墙钟预算都失效（墙钟检查点也在同一个 hook 里）。
实测记录见 `/tmp/report-lua-core-b.md` §8。

同一根因还派生出两个次要现象：
- 是否挂死取决于 hook tick 恰好落在哪一帧 —— 追加不同长度的外层字节码会让结果在「中止」和「挂死」之间跳变，
  `N=500` 两次测得不同结果。不是固定阈值问题，是对齐问题。
- 预算指针的 `aborted` 字段在单次 `evaluate` 内不复位，导致「一次被吞掉的超时」之后的**真实** Lua 错误
  会被误判成超时并多重建一次 `lua_State`（性能问题，非安全问题）。

**L3（默认配置 + 资源打包 + 启动复制）开工前必须回答：配置求值到底要不要防这种输入。**

三种做法，代价从低到高：

| 方案 | 做法 | 代价 | 有效性 |
| :--- | :--- | :--- | :--- |
| **A（推荐）** | 配置求值时**不打开 `coroutine`，并把 `pcall` / `xpcall` / `error` 置为 nil** | 用户在配置里不能写 `pcall`，但这本来就不是配置该有的东西 | 高 —— 没有 `pcall` 就无处吞掉 error |
| B | hook 里不用 `luaL_error`，改 `lua_yield`，外层检测到 yield 就丢弃整个 `lua_State` | 要验证 Lua 5.4 hook 里 yield 的语义，`pcall` 之后的行为要单独测 | 中高 |
| C | 配置求值放到独立 OS 线程的独立 `lua_State`，超时后放弃那个线程 | 线程泄漏风险；`lua_close` 一个正在跑的 state 不安全 | 高但最复杂 |
| D | 配置求值放进可杀死的子进程 | 进程管理、IPC、平台差异 | 最高但最重 |

**推荐 A**：配置是纯数据，不需要 `pcall`。同理 `coroutine` 也不需要。
B/C/D 都留着，等真有人需要「配置里写逻辑」时再说。

注意：`io` / `package` / `debug` 在 B 的实现里**已经**不打开了（`spool_lua_openlibs_config_safe`）。
还留着的是 `coroutine`、`pcall`、`xpcall`、`os`。`os` 要不要留也一并定 ——
`os.getenv` 可能有用，`os.execute` 是执行任意命令。

## 5. 错误处理

与现有 JSON 行为保持一致（`Sources/SpoolKit/Models/LayoutConfig.swift:265-278`）：

| 情况 | 行为 |
| :--- | :--- |
| 文件不存在 | 复制默认配置，正常加载 |
| 语法错误 | `stderr` 一行（含 `config.lua:行号:` 前缀）→ 整份回退内置默认 |
| 运行时错误 | 同上 |
| 超时 / 死循环 | 同上，消息说明是超时 |
| 某个字段类型不对 | 同上，**整份回退**（不是只忽略那个字段） |
| 某个字段缺失 | 用内置默认（不是错误） |
| 未知字段 | 忽略（保持向前兼容） |

**不重启就不重载**（与现状一致，`DESIGN_SPEC.md` 有记录）。


## 5bis. 旧 Lua 格式（Rust 时代的 `spool.setup`）不迁移 —— 操作者已定

`~/.config/spool/init.lua` 可能是 Rust 版本留下的旧格式：

```lua
spool.setup { options = { ... }, bar = { ... } }
spool.bind("cmd+h", spool.action.window.focus_west)
```

新格式是纯字段赋值（`gap = 12`、`keys = { {chord = ..., action = ...} }`）。两者不兼容，
新版本加载旧文件会停在 `attempt to index a nil value (global 'spool')`，然后整份回退内置默认。

**操作者 2026-11-09 决定：不做迁移，也不加特殊提示（方案 A：什么都不做）。**

理由（我记录的理解，操作者只回了一个「A」）：
- 不自动转换：Rust 时代的字段与新格式未必一一对应，转换逻辑复杂且容易转错
- 不加提示：`config check` 已经把错误打出来，用户主动检查时能看到
- `config reset` 已经提供了显式出路：用户想要新格式就跑一次 `spool config reset`（会先备份）

**后果（接受）**：升级后旧格式配置不生效，daemon 用默认配置启动，用户如果不主动跑
`spool config check` 不会知道。这一点在 `docs/HANDOVER.md` 的「尚未验证的行为」里要提一句。

## 6. 新增 CLI 子命令

| 命令 | 行为 |
| :--- | :--- |
| `spool config path` | 打印 `~/.config/spool/init.lua` 的绝对路径 |
| `spool config check` | 只求值不加载，成功打印 `ok`，失败打印错误并 `exit(1)` |
| `spool config reset` | 备份现有 `init.lua` → `init.lua.bak`，然后用 `Sources/SpoolKit/Resources/default.lua` 覆盖；若 `init.lua` 不存在则直接创建 |
| `spool config show` | 打印内置默认配置的全文（方便用户看有哪些字段） |

全部走 RPC（`RPCMethod` 加 `config`），CLI 只负责拼参数与打印。
`config reset` 需要 daemon 重载吗 —— **不需要**，它只改磁盘文件，用户下次启动生效（与「无热重载」一致）。
但要在输出里明确写「重启 daemon 后生效」。

## 7. 快捷键接线

- `GlobalHotkeyManager.mapKeyCodeToAction` 整体删除
- 新增：从配置读 `keys`，构造 `[(KeyChord, Action)]` 表
- 事件回调里：按 `(modifiers, keyCode)` 查表，命中就派发并吞掉事件
- `Action` 需要一个「配置字符串 → Action」的映射（`"focusLeft"` → `.focusLeft` 等 12 个）
- 修饰键现在是硬编码 `⌥⌘`（`GlobalHotkeyManager.swift:155`），要改成按配置匹配

## 8. 任务拆分（粒度，一个任务一件事）

| 序 | 任务 | 依赖 | 说明 |
| :--- | :--- | :--- | :--- |
| L1 | vendoring Lua 5.4.7 + `LuaRuntime` | — | 进行中 |
| L2 | `KeyChord` 解析（字符串 → 修饰键 + 虚拟键码） | — | 进行中 |
| L3 | 默认配置文件 + 资源打包 + 启动复制 | L1 | |
| L4 | `LayoutConfig` 从 JSON 切到 Lua | L1、L3 | 一次性替换，保留 `LayoutConfig.default` 作为内置兜底 |
| L5 | `spool config` 四个子命令（path/check/reset/show） | L3、L4 | |
| L6 | 快捷键接线（删 `mapKeyCodeToAction`，改为查配置表） | L2、L4 | |

**L3 与 L4 可以合并成一个任务**（都动 `LayoutConfig` 和资源），但 L5、L6 必须分开。
理由：L5 只动 `Server.swift` / `main.swift` / `RPCProtocol.swift`，L6 只动 `GlobalHotkeyManager` + `AppDelegate`，
文件不重叠但逻辑独立，合在一起会让审核无法判断哪部分出错。

## 9. 审核要点（每份任务书都要抄进去）

1. **不许让 `lua_State` / `OpaquePointer` / `CGEventFlags` / `NSEvent.ModifierFlags` 出现在 `SpoolKit` 的 `public` API 上**
   （`AGENTS.md §3.1`）
2. **`deinit` 必须 `lua_close`**，不许为了绕开 Swift 6 编译限制就不关
3. **所有 `lua_*` 调用必须配平栈**（push 几个 pop 几个）
4. **错误消息必须含 chunk name 与行号**（chunkName 用 `"=config.lua"` 形式）
5. **不许引入外部 SwiftPM 依赖**（LuaSwift 已消失，见 `/tmp/task-lua-core-a.md` §2）
6. **必须保留 `docs/third-party/LUA-LICENSE.txt`**（Lua 是 MIT，`Copyright © 1994–2024 Lua.org, PUC-Rio`）

## 10. 实施结果（2026-11-10 完成）

| 步 | 内容 | commit | 测试 |
| :--- | :--- | :--- | :--- |
| L1 | vendoring Lua 5.4.7 + `LuaRuntime` | `7cfa37e` | 214 |
| L2 | `KeyChord` 解析 | `72e895c` + `ce52ace` | 187 |
| L3+L4 | `default.lua` 资源 + 启动复制 + `LayoutConfig` 切 Lua | `f64adc9` + `c88a892` | 237 |
| L5 | `spool config` 四子命令 | `c89c38e` + `a77c4e3` | 269 |
| L6a | 删 `mapKeyCodeToAction`，`KeyBindingTable` | `9ca39d7` | 295 |
| L6b | `AppDelegate` 接线 | `5b8aa79` + `be592ca` | 295 |

**最终状态**：main `8c8160c`，295 tests / 22 suites，clean。

### 实施中偏离或补充原设计的四处

1. **§4bis 的沙箱方案 A 已实施并实测有效。**
   清掉 `coroutine` / `pcall` / `xpcall` / `error` 后，
   `while true do pcall(function() while true do end end) end` 从「>320 秒不返回」变成「0.95 毫秒中止」。
   额外发现：纯 Lua **无法**重新装回错误捕获（`pcall = function(f) return f() end` 之后死循环仍会被中止），
   因为真正的错误捕获需要 C 层的 `setjmp`/`longjmp`。所以这是结构性防护。

2. **默认配置的资源路径改成了 `Sources/SpoolKit/Resources/default.lua`**（原设计写 `config/default.lua`）。
   理由：`resources: [.copy("../../config")]` 会拷整个目录，将来目录里放进备份、临时文件或密钥会被静默打进发布包。

3. **`keys` 的解析结果放进了 `LayoutConfig.keyBindings` 字段**，而不是独立函数。
   理由：`LayoutConfig` 是配置的完整表示；独立函数会让调用方二次读文件、二次起 `LuaRuntime`。

4. **`LayoutConfig.default.keyBindings` 是空列表**，12 条默认只在 `default.lua` 一处。
   §1 的 C1 说「默认配置里写出 12 个键位」，指的是**随工程提供的 `default.lua`**，
   不是 `LayoutConfig` 的内置默认值。两者是不同层次：前者是「新装用户拿到什么文件」，
   后者是「配置加载失败时的兜底」。让兜底为空是 fail-safe —— 用户写 `keys = {}` 或配置写坏时
   不该被意外恢复快捷键。

### 已知缺口（不影响功能，记录备查）

- **`retile()` 的调用本身没有单元测试守护**：变异移除修复后 295 条测试仍全绿，
  因为 `WindowModel.retile()` 硬编码调 `SpoolKit.visibleWindows()`，没有可注入抽象。
- **`AppDelegate` 的接线没有自动化测试**：它是 `executableTarget`，`SpoolKitTests` 够不到。
- **旧格式 `spool.setup` 不迁移**（§5bis，操作者已定）。
