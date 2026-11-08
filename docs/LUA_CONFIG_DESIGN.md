# Lua 配置改造：完整设计（协调者据操作者答复定稿）

操作者 2026-11-08 已确认下列四点，其余细节由本文档定稿。后续任务书按此执行。

## 1. 操作者原话（不可改写的判据）

| 编号 | 原话 | 落实 |
| :--- | :--- | :--- |
| A | `~/.config/spool/init.lua` | 配置路径就是这个，不再是 `config.json` |
| B | 重置命令：可以 | `spool config reset`，覆盖前备份 `init.lua.bak` |
| C1 | 默认不要有默认快捷键，但 `keys = {}` 不要用空表，里面只留默认的键位配置，用户可以直接更改 | `config/default.lua` 里写出当前 12 个键位（`⌥⌘R` 等），用户改数值而不是从空白开始 |
| D | 整份退回默认。配置应该有超时时间。循环的话应该直接杀掉，然后用默认配置 | 求值设 instruction 上限 + 墙钟上限，任一触发即中止，整份回退内置默认 |

## 2. 文件与路径

| 项 | 路径 |
| :--- | :--- |
| 内置默认配置（随工程，编译进资源包） | `config/default.lua` |
| 用户配置 | `~/.config/spool/init.lua` |
| 备份（`reset` 时产生） | `~/.config/spool/init.lua.bak` |

**启动行为**：
- `init.lua` 不存在 → 从资源包复制 `default.lua` 到 `init.lua`，然后正常加载
- `init.lua` 存在 → **不动它**，直接加载

## 3. 默认配置的内容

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

## 6. 新增 CLI 子命令

| 命令 | 行为 |
| :--- | :--- |
| `spool config path` | 打印 `~/.config/spool/init.lua` 的绝对路径 |
| `spool config check` | 只求值不加载，成功打印 `ok`，失败打印错误并 `exit(1)` |
| `spool config reset` | 备份现有 `init.lua` → `init.lua.bak`，然后用 `config/default.lua` 覆盖；若 `init.lua` 不存在则直接创建 |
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
| L3 | `config/default.lua` + 资源打包 + 启动复制 | L1 | |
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
