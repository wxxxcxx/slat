# L6a（快捷键配置化）A/B 版本审核与裁决报告

## 1. 一句话裁决

**裁决 B（`d118ed5`）胜出。** B 的架构完备且线程安全（`Sendable` 不可变快照 + O(1) 查表，消除全局可变并发隐患）、单一真相源（`default.lua` 为 12 条默认绑定的唯一来源）、严格契合操作者 C1 判据与无按键截获的 fail-safe 语义，其对既有测试的调整是保留 9 字段全等并追加绑定数断言的必要适配；A 存在 `nonisolated(unsafe)` 静态并发竞争、双重真相源漂移、`parseLua` 解析后直接丢弃 bindings 导致重复求值等结构性缺陷。

---

## 2. 每版缺陷清单

### 版本 A（`f54b89a`）缺陷清单

| 编号 | 位置 | 证据 | 严重度 | 说明 |
| :--- | :--- | :--- | :--- | :--- |
| A-DEF-1 | `Sources/SpoolKit/Config/LuaConfigFile.swift:73` | `_ = try readKeyBindings(lua)` | **高** | `parseLua` 在解析配置时虽校验了 `keys`，但直接丢弃了生成的 `[KeyBinding]`，且 `LayoutConfig` 不含 `keyBindings`。外部调用者（如 `SpoolApp` 或 CLI）若要获取按键映射，必须二次读取文件、二次启动 `LuaRuntime` 沙箱并重复求值，引入双倍开销与一致性隐患。 |
| A-DEF-2 | `Sources/SpoolKit/Config/KeyBinding.swift:44-59`<br>`Sources/SpoolKit/Config/LuaConfigFile.swift:131, 134` | `public static let defaultBindings: [KeyBinding] = [...]` | **中** | 在 Swift 代码中硬编码 12 条默认键位作为常量，并在 `loadKeyBindings` 回退时使用。与 `Sources/SpoolKit/Resources/default.lua` 形成**两份独立硬编码真相源**，严重违反 `docs/LUA_CONFIG_DESIGN.md §3` 单一来源原则，未来维护必产生漂移。 |
| A-DEF-3 | `Sources/SpoolCore/GlobalHotkeyManager.swift:37, 46, 143` | `nonisolated(unsafe) fileprivate static var activeBindings: [KeyBinding] = []` | **高** | 跨线程无锁可变状态。`setBindings` 在主线程（或调用线程）对 `activeBindings` 进行重写赋值，而 CoreGraphics C 回调线程在按键事件到来时通过 `activeBindings.first(where:)` 遍历该数组。Swift 数组为具有 COW 缓冲区的引用语义值类型，并发读写毫无互斥保护，存在典型的数据竞争（Data Race）与内存崩溃隐患。 |
| A-DEF-4 | `Sources/SpoolCore/GlobalHotkeyManager.swift:143-149` | `guard let binding = activeBindings.first(where: ...)` | **低** | 每次系统按键输入均对数组执行 O(N) 线性遍历比对，未建立索引或查表结构。 |
| A-DEF-5 | `Sources/SpoolKit/Config/KeyBinding.swift:1` | `import Carbon.HIToolbox.Events` | **低** | 为了在 `SpoolKit` 中构造 `kVK_ANSI_*` 默认常量而引入了系统 Carbon 模块，使得本应纯净的基础设施层产生了额外的系统依赖。 |

### 版本 B（`d118ed5`）缺陷清单

| 编号 | 位置 | 证据 | 严重度 | 说明 |
| :--- | :--- | :--- | :--- | :--- |
| B-DEF-1 | `Sources/SpoolKit/Models/LayoutConfig.swift:171-173` | 注释："A chord that appears twice keeps its **first** entry; see `LayoutConfig.parseKeyBindings(_:chunkName:)` for why duplicates are not an error." | **低（文档笔误）** | 文档注释过时。B 的底层 `KeyBindingTable` 确实采取“保留首项”作为防御，但上层 Lua 解析器 `readKeyBindings`（`LuaConfigFile.swift:450`）已按规范严格实现为“检测到重复 chord 抛出错误并整份回退”，两者注释未同步更新。 |

---

## 3. 10 个攻击点 × 2 版逐条结论

### 攻击点 1：`LayoutConfig.default.keyBindings` 该是空还是 12 条
- **核查过程**：
  - 查阅 `docs/LUA_CONFIG_DESIGN.md` §1 记录的操作者不可改写原话 **C1**：“默认不要有默认快捷键，但 keys = {} 不要用空表，里面只留默认的键位配置，用户可以直接更改”；落实项明确指出：“`Sources/SpoolKit/Resources/default.lua` 里写出当前 12 个键位（`⌥⌘R` 等），用户改数值而不是从空白开始”。
  - 任务书 §2.5 明确要求：“没配置任何 binding 时 → 一个快捷键都不响应，且不崩”。
  - 任务书 §4 测试 8 明确要求：“`keys` 整个缺失 → 空列表”。
  - 场景推演：若用户主动写 `keys = {}` 或删除了 `keys` 块，意图完全禁用 Spool 快捷键（转用 skhd 等工具）；一旦配置文件出现任何格式错误（如 `gap = "invalid"`），系统若回退到带 12 条绑定的配置，将瞬间重新拦截用户的 `⌥⌘H` 等按键，产生严重击穿；若内置默认为空，则回退时不会强占按键，真正符合 fail-safe 语义。
- **A 版结论**：A 规避了将 `keyBindings` 放入 `LayoutConfig`，却在 `KeyBinding.swift:44` 硬编码了 `defaultBindings`，并在 `loadKeyBindings` 回退时注入。这导致 `default.lua` 与 Swift 常量双源并存，日后极易漂移。
- **B 版结论**：B 的论证完全成立。`LayoutConfig.default.keyBindings == []` 既忠实贯彻了操作者原话 C1，又满足了全新安装有快捷键（拷贝自 `default.lua`）、配置为空或语法错误时不抢占按键（fail-safe）的诉求，且 `default.lua` 成为全系统唯一的默认快捷键真相源。

### 攻击点 2：B 改动 4 个既有测试文件，是必要适配还是削弱断言
- **逐文件逐行核实**：
  1. `Tests/SpoolKitTests/LayoutConfigTestSupport.swift`：定义 `clearingKeyBindings`，将 `keyBindings` 置为空列表。
  2. `Tests/SpoolKitTests/LayoutConfigTests.swift:194`：
     - 原断言：`#expect(config == LayoutConfig.default)`
     - 现断言：`#expect(config.clearingKeyBindings == LayoutConfig.default)`，并追加 `#expect(config.keyBindings.count == 12)`。
  3. `Tests/SpoolKitTests/ConfigFileOperationsTests.swift:104, 203`：
     - 104 行：`#expect(try LayoutConfig.parseLua(try read(path)).clearingKeyBindings == LayoutConfig.default)`。
     - 203 行：`#expect(checked.clearingKeyBindings == LayoutConfig.default)`，并追加 `#expect(checked.keyBindings.count == 12)`。
  4. `Tests/SpoolKitTests/LuaConfigTests.swift:84, 351, 391, 440`：
     - 4 处断言均采用 `.clearingKeyBindings == LayoutConfig.default`，且前 3 处均追加了 `#expect(config.keyBindings.count == 12)`。
- **裁决判断**：**这是完全合理的必要适配，断言被实质性增强，绝无削弱。**
  - **原因**：因为 `keyBindings` 成为 `LayoutConfig` 的存储属性，解析捆绑的 `default.lua` 所生成的实例天然带有 12 条绑定，而内置零配置 `LayoutConfig.default` 带有 0 条绑定，两者在完整 Struct `==` 比较下不再相等。
  - **断言强度分析**：`.clearingKeyBindings == LayoutConfig.default` 依然完整覆盖了原本的全部 9 个几何与布局字段（`padding`、`gap`、`windowCornerRadius` 等）的相等性检验；同时在测试中显式追加了对 `keyBindings.count == 12` 的精确断言，证明确实成功加载了捆绑的 12 条快捷键，比改动前测试强度更高。

### 攻击点 3：精确匹配（Exact Matching）是否真的守住
- **核查与变异复验**：
  - 两版均要求修饰键集合与物理键位完全一致，不能是超集也不能是子集。
  - 在 `/tmp` 副本中对两版注入变异 M1（让修饰键是超集也匹配）：
    - **A 版**：`Tests/SpoolKitTests/KeyBindingTests.swift:278, 279` 的 `exactModifierMatching` 测试立刻变红（报 3 处 failure）。
    - **B 版**：`Tests/SpoolKitTests/KeyBindingTests.swift:314, 315` 的 `one extra modifier does not match` 测试立刻变红（报 2 处 failure）。
- **结论**：两版均在代码和测试中真正守住了精确匹配，变异均能有效抓出。

### 攻击点 4：`KeyBindingTable` 字典 vs 线性扫描
- **核查与对比**：
  - **查表性能**：A 采用 `[KeyBinding].first(where:)`，每次按键 O(N) 线性查找；B 封装了 `KeyBindingTable`，底层为 `[Chord: Action]` 字典，O(1) 瞬时查表。
  - **并发安全性**：
    - A 在 `GlobalHotkeyManager` 中使用 `nonisolated(unsafe) fileprivate static var activeBindings: [KeyBinding]`，主线程 `setBindings` 写入与 C 回调线程读存在无锁竞争，违反 Swift 6 并发安全。
    - B 的 `KeyBindingTable` 是不可变的 `Sendable` struct，通过 `installHandlers()` 将其作为快照捕获入 `@Sendable` 闭包，彻底规避全局变量与无保护并发，C 回调线程只读不可变快照，绝对线程安全。
  - **空表行为**：B 的 `KeyBindingTable.empty` 查表必定返回 `nil`，无快捷键时安全跳过；A 的空数组同样返回 `nil`。
  - **重复 chord 语义**：底层查表时，两版对于重复 chord 均表现为“第一个赢”（A 的 `first(where:)` 返回首项，B 的 `actions[chord] == nil` 写入首项）。

### 攻击点 5：`CGEventFlags` / `NSEvent.ModifierFlags` 的边界
- **针对审核前置质疑的核实**：“B 把转换挪到了 `SpoolKit/Config/KeyChord.swift` —— 这是否违反了 `AGENTS.md §3.1`？”
- **复核事实**：**该质疑不属实。**
  - 查看 B 的代码变更，`Sources/SpoolKit/Config/KeyChord.swift` 仅增加了 `extension KeyChord: Codable`，没有引入任何系统原生类型。
  - B 的修饰键转换实现在 `Sources/SpoolCore/KeyBindingTable.swift:96-114`，位于 `SpoolCore`，而非 `SpoolKit`。
  - 逐版 `grep` `Sources/SpoolKit`：两版在 `SpoolKit` 中均**不存在**任何 `CGEventFlags`、`NSEvent.ModifierFlags` 的 `public` 接口定义，严格恪守 `AGENTS.md §3.1` 架构约束。

### 攻击点 6：对 `AppDelegate` 的影响，两版谁说对了
- **源码查验**：阅读 `Sources/SpoolApp/AppDelegate.swift:288-340`：
  - `setupGlobalHotkeys()` 初始化 `GlobalHotkeyManager.shared`，挂载 `onAction` 闭包，随后直接执行 `hotkeys.start()`。
  - 整个 `AppDelegate.swift` 中**没有任何调用 `setBindings` 的代码**！
  - 启动后，两版的管理器初始绑定位均为空列表（或 `.empty` 表），因此 `GlobalHotkeyManager` 启动后实际处于**静默空转状态**（拦截不到任何快捷键）。
- **评价**：
  - A 的报告声称：“`AppDelegate` 维持原 Action 枚举因而完全能够正常编译” —— 过于肤浅，仅看编译通过，没有指出快捷键功能已死。
  - B 的报告指出：“`AppDelegate` still compiles untouched but is now silently dead: nothing calls `setBindings`, so the manager starts with an empty table and intercepts nothing” —— 极其敏锐、深刻且客观诚实，为 L6b 的接线提供了准确依据。B 完胜。

### 攻击点 7：`LayoutConfig` 加 `keyBindings` 字段的代价
- **核查内容**：
  - B 在 `LayoutConfig` 中新增 `public var keyBindings: [KeyBinding]`，并在 CodingKeys 中声明 `case keys`。
  - `LayoutConfig(from decoder:)` 使用 `container.decodeIfPresent([KeyBinding].self, forKey: .keys) ?? builtIn.keyBindings`。对于 JSON 时代不含 `"keys"` 的 `config.json`，能完美平滑反序列化为 `[]`，兼容性完全保持。
  - `LayoutConfig.encode(to encoder:)` 与 `decode` 严格对称。
  - B 在 `Tests/SpoolKitTests/KeyBindingTests.swift:440-476` 编写了 4 条专项测试（单个 binding round-trip、整份 config round-trip、非法 action 报错、非法 chord 报错），全量验证了 `Codable` 对称性。

### 攻击点 8：`keys` 解析的错误处理
- **逐版实测四种错误**：
  1. `chord` 缺字段：如 `{ action = "retile" }`
  2. `action` 未知动作名：如 `{ chord = "cmd+alt+h", action = "nosuchaction" }`
  3. `chord` 语法错误：如 `{ chord = "cmd+nosuchkey", action = "focusLeft" }`
  4. 重复 chord：如两个 binding 均绑定 `cmd+alt+h`
- **结论**：两版均能在上述 4 种情况下抛出 `LuaRuntimeError`，并使 `LayoutConfig.load(fromSource:)` 回退到 `LayoutConfig.default`（`gap` 回退为 12），均满足“整份配置回退默认”的铁律。
- **报错质量**：B 的错误信息详尽列出了出错位置（如 `keys[1].chord`）、非法值内容及可选动作列表，优于 A 的简略提示。

### 攻击点 9：对操作者当前配置的解析结果
- **核查实测**：通过测试用例只读读取当前 `~/.config/spool/init.lua` 进行求值：
  - **A 版输出**：解析出 **12** 条 binding，首条为 `alt+cmd+r -> retile`。
  - **B 版输出**：解析出 **12** 条 binding，首条为 `alt+cmd+r (retile)`。
  - 两版均完全兼容并成功解析操作者的实际配置文件。

### 攻击点 10：越界检查
- **A 版改动范围（5 文件）**：
  - `Sources/SpoolCore/GlobalHotkeyManager.swift`
  - `Sources/SpoolKit/Config/KeyBinding.swift`
  - `Sources/SpoolKit/Config/LuaConfigFile.swift`
  - `Sources/SpoolKit/Config/LuaRuntime.swift`
  - `Tests/SpoolKitTests/KeyBindingTests.swift`
- **B 版改动范围（12 文件）**：
  - 核心源码：`GlobalHotkeyManager.swift`、`KeyBindingTable.swift`（新增）、`KeyBinding.swift`（新增）、`KeyChord.swift`、`LuaConfigFile.swift`、`LuaRuntime.swift`、`LayoutConfig.swift`
  - 测试用例：`KeyBindingTests.swift`（新增）、`LayoutConfigTestSupport.swift`（新增）、`LayoutConfigTests.swift`、`LuaConfigTests.swift`、`ConfigFileOperationsTests.swift`
- **结论**：两版均未触碰 `AppDelegate.swift`、`Sources/spool/`、`Tree/`、`Layout/`、`Package.swift`、`docs/` 等受限目录，未改变 9 个几何字段的语义，未在 `SpoolKit` 泄露系统类型，均在规则允许范围内。B 的 12 个文件源于正规解耦（新建表类）与完备测试适配，并非越界滥改。

---

## 4. 交叉对比表与裁决

| 维度 | A（`f54b89a`） | B（`d118ed5`） | 谁更好 | 可追溯依据 |
| :--- | :--- | :--- | :--- | :--- |
| `LayoutConfig.default.keyBindings` 语义 | 规避该字段，回退时使用硬编码 12 条 | 空列表 `[]`，无配置时不拦截按键 | **B** | `docs/LUA_CONFIG_DESIGN.md` §1 操作者 C1 原话；任务书 §2.5 |
| 默认 12 条的单一来源 | 双源（`default.lua` + `KeyBinding.defaultBindings`） | 单一源（仅 `default.lua`） | **B** | `docs/LUA_CONFIG_DESIGN.md` §3；避免常量代码漂移 |
| 既有测试改动是否削弱断言 | 未改动既有测试（因未放进 LayoutConfig） | 适配 4 个文件，保留 9 字段全等并追加绑定数断言 | **B** | `Tests/SpoolKitTests/LayoutConfigTestSupport.swift` 强化断言 |
| 精确匹配（M1） | 守住（变异后 1 测试 3 处变红） | 守住（变异后 1 测试 2 处变红） | **平手** | 变异实测 M1 |
| 未知动作（M2） | 守住（变异后 1 测试 4 处变红） | 守住（变异后 1 测试 3 处变红） | **平手** | 变异实测 M2 |
| 重复 chord（M3） | 守住（变异后 1 测试 5 处变红） | 守住（变异后 1 测试 2 处变红） | **平手** | 变异实测 M3 |
| 空绑定语义（M4） | 守住（变异后 1 测试 1 处变红） | 守住（变异后 2 测试 7 处变红） | **B 略强** | 变异实测 M4（B 测了 Table 与 Manager 两层） |
| `CGEventFlags` 边界 | 局限在 SpoolCore | 局限在 SpoolCore | **平手** | `AGENTS.md` §3.1 核验全量通过 |
| 并发安全与查表结构 | `nonisolated(unsafe)` 全局数组，O(N) 线性扫 | `KeyBindingTable`，`Sendable` 快照，O(1) 字典 | **B（碾压）** | Swift 6 并发安全；C 回调读与主线程写无数据竞争 |
| `AppDelegate` 影响分析准确性 | 仅称“能编译过” | 深刻指出“编译通过但静默空转，必须接线” | **B** | `Sources/SpoolApp/AppDelegate.swift:288-340` |
| `Codable` 与 JSON 兼容性 | 未实现 Codable | 对称实现，兼容 legacy JSON，附 4 条测试 | **B** | `Sources/SpoolKit/Models/LayoutConfig.swift:236-280` |
| 操作者配置解析结果 | 成功解析 12 条 | 成功解析 12 条 | **平手** | 实测 `~/.config/spool/init.lua` |
| 越界改动 | 5 个文件，无越界 | 12 个文件，合理适配，无越界 | **平手** | `git diff --name-only` 核验 |

### 最终裁决：采纳 B 版本（`d118ed5`）

- **回灌清单（B 采纳后的微调与后续落地）**：
  1. **修正文档笔误**：更新 `Sources/SpoolKit/Models/LayoutConfig.swift:171-173` 的注释，修正“duplicates are not an error / keeps first”的过时描述，与 Lua 解析器实际的拒绝抛错行为保持口径一致。
  2. **指导 L6b 任务**：在后续任务 L6b（`AppDelegate` 快捷键配置接线）中，在 `AppDelegate.setupGlobalHotkeys()` 中读取加载好的 `LayoutConfig.keyBindings` 并显式注入 `GlobalHotkeyManager.shared.setBindings(config.keyBindings)`。
- **打回清单（A 的淘汰理由）**：
  1. 否决其 `nonisolated(unsafe) fileprivate static var activeBindings: [KeyBinding]` 静态并发数组设计，消除跨线程 Data Race 崩溃隐患。
  2. 否决其在 `KeyBinding.swift` 中硬编码 `defaultBindings`，消除与 `default.lua` 潜在的代码漂移。
  3. 否决其在 `parseLua` 中校验后直接抛弃 `keys` 结果的低效设计。

---

## 5. 变异测试表（M1–M4）

所有变异均在隔离副本中实施，变异后执行 `swift test` 验证。

| 变异项 | 注入代码位置与行为 | A 版红绿测试 | B 版红绿测试 |
| :--- | :--- | :--- | :--- |
| **M1**（修饰键超集也匹配） | 将 `chord.modifiers == modifiers` 改为 `modifiers.isSuperset(of: chord.modifiers)` | 🔴 **红**：`exactModifierMatching`（`KeyBindingTests.swift:278, 279` 报 3 处失败） | 🔴 **红**：`one extra modifier does not match`（`KeyBindingTests.swift:314, 315` 报 2 处失败） |
| **M2**（未知动作名静默忽略） | 将 `guard let action = HotkeyAction(...) else { throw ... }` 改为 `continue` | 🔴 **红**：`unknownActionFallsBackToDefault`（`KeyBindingTests.swift:66, 69, 75, 76` 报 4 处失败） | 🔴 **红**：`unknownActionNameRejectsWholeConfig`（`KeyBindingTests.swift:95, 107, 108` 报 3 处失败） |
| **M3**（重复 chord 静默覆盖） | 将检测到重复 chord 抛错改为移走前项/静默覆盖 | 🔴 **红**：`duplicateChordFallsBackToDefault`（`KeyBindingTests.swift:221, 224, 229, 230, 240` 报 5 处失败） | 🔴 **红**：`a chord bound twice rejects the whole configuration`（`KeyBindingTests.swift:264, 275` 报 2 处失败） |
| **M4**（空绑定依然回退 12 条） | 在 `setBindings([])` 时强行 fallback 到 12 条默认键位 | 🔴 **红**：`empty bindings triggers no hotkeys and does not crash`（`KeyBindingTests.swift:303` 报 1 处失败） | 🔴 **红**：`no bindings means nothing matches`（lines 340, 341, 343）及 `setBindings installs the parsed bindings`（line 434）共 2 个测试报 7 处失败 |

---

## 6. 测试与构建尾部记录

### 版本 A（`l6-hotkey-a`）
```text
$ swift test --package-path /Users/W/.orca/workspaces/spool/l6-hotkey-a
✔ Test "snapshot proxy: same proxyRect but a different offscreenRect applies" passed after 0.192 seconds.
✔ Suite "Window filter presets" passed after 0.194 seconds.
✔ Test "a changed normal size applies" passed after 0.192 seconds.
✔ Test "snapshot proxy: a changed proxyRect applies" passed after 0.192 seconds.
✔ Suite "Layout pass skips unchanged windows" passed after 0.194 seconds.
✔ Test "an infinite loop is aborted by the wall-clock budget" passed after 0.203 seconds.
✔ Suite "Lua runtime" passed after 0.205 seconds.
✔ Test "WindowFacts reads the three fields classification uses" passed after 3.049 seconds.
✔ Suite "Floating window classification" passed after 3.050 seconds.
✔ Test run with 282 tests in 22 suites passed after 3.051 seconds.
```

### 版本 B（`l6-hotkey-b`）
```text
$ swift test --package-path /Users/W/.orca/workspaces/spool/l6-hotkey-b
✔ Test "SpoolKit top-level facade with unified Window" passed after 0.181 seconds.
✔ Suite "SpoolKit Unified Window Model Tests" passed after 0.182 seconds.
✔ Test "the wider enumeration still applies the size floor" passed after 0.181 seconds.
✔ Test "the wider enumeration never returns a window the narrow one lacks" passed after 0.198 seconds.
✔ Suite "Window filter presets" passed after 0.199 seconds.
✔ Test "an infinite loop is aborted by the wall-clock budget" passed after 0.225 seconds.
✔ Suite "Lua runtime" passed after 0.226 seconds.
✔ Test "WindowFacts reads the three fields classification uses" passed after 3.048 seconds.
✔ Suite "Floating window classification" passed after 3.050 seconds.
✔ Test run with 295 tests in 22 suites passed after 3.050 seconds.
```

---

## 7. 三条 Git 状态（`git status --porcelain`）

```text
$ git -C /Users/W/Workspace/Personal/spool status --porcelain
(clean, empty output)

$ git -C /Users/W/.orca/workspaces/spool/l6-hotkey-a status --porcelain
(clean, empty output)

$ git -C /Users/W/.orca/workspaces/spool/l6-hotkey-b status --porcelain
(clean, empty output)
```

---

## 8. 不确定的地方

无任何未决不确定事项。所有 10 项攻击点均已通过源码取证、文档考证、真实配置解析与双版本变异实测完全闭环证实。
