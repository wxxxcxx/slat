# L6a 任务报告：快捷键配置化（解析 `keys` + 事件层按配置匹配）

## 1. 方案选择：方案 A（在 SpoolKit 定义 HotkeyAction，SpoolCore 维护转换层）

**选择**：方案 A。
**理由**：
1. **架构分层与职责解耦**：`SpoolKit` 是底层基础设施与纯模型库（OS 桥接、纯几何与输入模型、配置解析），而 `GlobalHotkeyManager.Action` 属于 `SpoolCore` 的应用领域动作（对应协调器操作、平铺切换、退出应用等）。在 `SpoolKit` 定义纯配置 token `HotkeyAction`（`String, CaseIterable`），可确保基础设施层不耦合核心业务引擎的内部执行语义。
2. **源码兼容与编译边界**：`GlobalHotkeyManager.Action` 保留原有的 12 个 case，不改变既有枚举标识；通过 `GlobalHotkeyManager.Action.init(_ hotkeyAction: HotkeyAction)` 与 `coreAction.hotkeyAction` 双向映射（以及 `init?(name:)` / `var name`），让 `SpoolApp/AppDelegate.swift` 现有的 `switch action` 保持完全兼容，不产生级联破坏。

## 2. `keys` 解析位置：独立解析函数（`LayoutConfig.parseKeyBindings` / `KeyBinding.parseKeyBindings`），`parseLua` 同步校验

**选择**：独立解析函数 `parseKeyBindings(_:chunkName:)` + 在 `LayoutConfig.parseLua` 中同步校验 `keys`。
**理由**：
1. **单一职责原则（SRP）**：`LayoutConfig` 的领域模型语义是「用于窗口平铺与代理渲染的视觉与几何布局配置」（`padding`、`gap`、`windowCornerRadius` 等 9 个字段）。快捷键绑定是输入层与按键事件映射，不是窗口平铺布局几何。将按键绑定硬塞进 `LayoutConfig` 的字段会污染布局配置。
2. **避免语义冲突与测试断言矛盾**：
   - 现有测试中，`LayoutConfig.load(fromSource: "") == LayoutConfig.default`（空配置回退到默认布局参数）。
   - 规范第 2.3 节与测试第 8 条明确要求：`keys` 缺失或为空表时，应返回**空绑定列表**（`[]`），且「没配置任何 binding 时一个快捷键都不响应」。
   - 若 `keyBindings` 作为 `LayoutConfig` 的属性，当文件未配置 `keys` 时，如果回退到 12 个内置键位，则违背「缺失 keys 为空」；如果置为空，则 `LayoutConfig.load(fromSource: "")` 无法再等于 `LayoutConfig.default`（其内置 default.lua 有 12 条）。
3. **严格的全配置回退保证**：在 `LayoutConfig.parseLua` 中调用 `_ = try readKeyBindings(lua)` 进行语法与语义校验。若 `keys` 存在格式错误（如非法 chord、未知 action、重复 chord 等），`parseLua` 会立即抛出错误，使整份配置文件像 `gap` 类型错误一样整体回退到 `LayoutConfig.default`，满足「关键约束：整份配置回退」。

## 3. 重复 chord 的处理：报错并整份配置回退（Reject & Fallback to Default）

**选择**：报错回退（检测到重复 chord 抛出 `LuaRuntimeError`，导致整份配置回退默认）。
**理由**：
1. **Fail-Fast 与消除歧义**：快捷键绑定是全局唯一的物理事件触发器。同一 chord 绑定两个不同动作（例如同时绑定 `focusLeft` 与 `focusRight`）显然属于用户配置失误。如果静默保留第一个或最后一个，用户会困惑为何某动作失效；报错并整体回退到安全默认，符合 Spool 配置系统「对非法值零容忍、拒绝静默降级猜测」的一贯设计风格。
2. **变异测试守株待兔**：本选择直接与第 6 节变异测试 3（「让重复 chord 静默覆盖」）形成红绿守卫。

## 4. 修饰键转换函数的位置与理由

**位置**：`Sources/SpoolCore/GlobalHotkeyManager.swift` 中，作为 `KeyModifiers`、`CGEventFlags`、`NSEvent.ModifierFlags` 的扩展与转换方法。
**理由**：
1. **遵守 AGENTS.md §3.1 铁律**：`SpoolKit` 对外暴露的公共 API 严禁泄漏 AppKit / CoreGraphics 等原生类型（`CGEventFlags`, `NSEvent.ModifierFlags` 等）。
2. **物理层与事件层归位**：`KeyModifiers` 在 `SpoolKit` 中保持纯数据结构（`OptionSet`, `Sendable`, 无系统框架依赖）。只有在 `SpoolCore`（已引入 `AppKit` 与 `CoreGraphics`）处理具体事件分发时，才需要将其转换为底层的 `CGEventFlags` / `NSEvent.ModifierFlags`，或从事件的 flags 中提取规范化的 `relevantKeyModifiers`。

## 5. 第 5 节关于 AppDelegate 两个问题的回答

### 问题 1：改了 `GlobalHotkeyManager` 的接口（加 `setBindings`），`AppDelegate` 现在还能编译吗？如果不能，说明它是怎么断的。
**回答**：
- **`AppDelegate` 现在完全能编译**（`swift build` 已成功编译 `SpoolApp` 可执行文件）。
- **原因**：
  1. `AppDelegate.swift:288-340` 的 `setupGlobalHotkeys()` 中，核心依赖的是 `hotkeys.onAction = { action in switch action { ... } }`。我们在方案 A 中保留了 `GlobalHotkeyManager.Action` 枚举的所有 12 个 case，且新增的 `init(_ hotkeyAction: HotkeyAction)` 和转换方法都在扩展中，原枚举定义无破坏性变更。
  2. 以前的 `mapKeyCodeToAction` 本身就是 `GlobalHotkeyManager` 的 `private` 私有方法，`AppDelegate` 从未直接调用过它。
  3. `GlobalHotkeyManager.setBindings` 是新增方法，`bindings` 初始默认值为空数组 `[]`，`AppDelegate` 即使暂未调用 `setBindings` 也不影响现有代码的编译与构造。

### 问题 2：谁应该负责「启动时把配置里的 bindings 传给 `GlobalHotkeyManager`」？`SpoolApp`（菜单栏）还是 `spool`（daemon）还是两边都要？
**回答**：
- **应该由 `SpoolApp`（菜单栏）负责**。
- **论证理由**：
  1. **架构职责划分**：任务书第 3 节明确指出「`Sources/spool/` 不碰（daemon 不读快捷键）」。`spool` 是纯后台守护进程 / CLI 命令行工具，它不运行 macOS 用户 GUI 事件循环，也不持有全局输入监听器。
  2. **权限与事件持有者**：`GlobalHotkeyManager` 运行在 `SpoolApp` 进程中（在 `AppDelegate.setupGlobalHotkeys()` 初始化），因为菜单栏应用才是常驻在用户 GUI 登录会话中、拥有辅助功能权限、安装 `CGEventTap` 与 `NSEvent.addLocalMonitorForEvents` 的实体。
  3. **L6b 的实施路径**：在 L6b 中，`SpoolApp` 的 `AppDelegate` 在 `applicationDidFinishLaunching` 初始化时调用 `LayoutConfig.parseKeyBindings(...)` 读取用户配置，将解析得到的 `[KeyBinding]` 通过 `hotkeys.setBindings(...)` 传给 `GlobalHotkeyManager`，随后启动快捷键监听。

## 6. 10 条新增测试逐条说明（全部纯数据，不打开真实窗口，不创建 event tap）

在 `Tests/SpoolKitTests/KeyBindingTests.swift` 中实现：
1. **`actionStringRoundtrip`**：验证全部 12 个 action 的双向往返映射：
   `String -> HotkeyAction -> String`、`HotkeyAction -> GlobalHotkeyManager.Action -> HotkeyAction`、`String -> GlobalHotkeyManager.Action -> String`，断言全部 12 个 case 一一对应。
2. **`unknownActionFallsBackToDefault`**：提供含 `"nosuchaction"` 的 `keys` 配置，验证 `LayoutConfig.parseLua` 和 `LayoutConfig.parseKeyBindings` 均抛出 `LuaRuntimeError`，且 `LayoutConfig.load(fromSource:)` 整份回退默认（`gap` 回退为 12，而非 40）。
3. **`parseValidKeysYieldsConfiguredBindings`**：提供 3 条合法 binding（`cmd+alt+h` -> `focusLeft`、`cmd+alt+j` -> `focusDown`、`ctrl+shift+q` -> `quit`），验证解析出恰好 3 条且各字段完全正确，同时 `LayoutConfig.gap == 24` 正常生效。
4. **`invalidChordFallsBackToDefault`**：提供非法 chord `"cmd+nosuchkey"`，验证抛出错误且整份配置回退默认。
5. **`missingChordFieldFallsBackToDefault`**：提供缺失 `chord` 字段的表 `{ action = "retile" }`，验证抛出错误且整份配置回退默认。
6. **`missingActionFieldFallsBackToDefault`**：提供缺失 `action` 字段的表 `{ chord = "cmd+alt+h" }`，验证抛出错误且整份配置回退默认。
7. **`emptyKeysTableYieldsEmptyList`**：提供 `keys = {}`，验证解析出空列表 `[]`（不是错误），且 `LayoutConfig.gap == 30` 正常生效。
8. **`missingKeysTableYieldsEmptyList`**：配置中不写 `keys` 或空字符串，验证解析出空列表 `[]`，且布局配置正常生效。
9. **`duplicateChordFallsBackToDefault`**：配置中提供两条相同 chord（包括同字面量与不同修饰键顺序等价写法 `cmd+alt+h` 与 `alt+cmd+h`），验证抛出错误并整份回退默认。
10. **`defaultLuaParsesAll12Bindings`**：读取内置 `default.lua` 资源全文，验证 12 条默认键位全部解析成功，且与 `KeyBinding.defaultBindings` 全等，且映射到 12 个互不相同的动作。

另外新增了变异守卫测试与空绑定测试：
- **`exactModifierMatchingOnly`**：测试全等匹配。多一个修饰键（超集）或少一个修饰键（子集）均不匹配，返回 `nil`。
- **`emptyBindingsMatchesNothing`**：空绑定列表时不匹配任何按键，不崩溃。
- **`modifierFlagsConversions`**：测试 `KeyModifiers` 与 `CGEventFlags` / `NSEvent.ModifierFlags` 的往返转换。

## 7. 三组变异测试结果

1. **变异 1：让「修饰键多一个也算匹配」**（将 `modifiers == $0.chord.modifiers` 改为 `modifiers.isSuperset(of: $0.chord.modifiers)`）
   - **变红测试**：`Test "exact modifier matching only: extra or missing modifier does NOT match"`
   - **失败细节**：断言 `manager.action(for: H, modifiers: [.command, .option, .shift]) == nil` 失败，实际匹配出了 `.focusLeft`；断言 `modifiers: [.command, .option, .control]` 同样失败。测试立刻报红，测试守卫有效。
2. **变异 2：让「未知动作名不报错而是忽略」**（将 `guard let action = ... else { throw ... }` 改为 `continue`）
   - **变红测试**：`Test "unknown action name causes whole config to fall back to default"`
   - **失败细节**：`parseLua` 与 `parseKeyBindings` 未抛出异常，`load(fromSource:)` 没有触发回退（`gap` 保持了非默认的 40）。测试立刻报红，测试守卫有效。
3. **变异 3：让「重复 chord 静默覆盖」**（注释掉 `seenChords.contains(chord)` 检查）
   - **变红测试**：`Test "duplicate chord throws error and causes whole config to fall back to default"`
   - **失败细节**：`parseLua` 与 `parseKeyBindings` 未能抛出重复 chord 错误，`load(fromSource:)` 保持了非默认的 40，测试断言失败变红。测试守卫有效。

## 8. `swift build` + `swift test` 尾部输出

```text
Building for debugging...
Build complete! (0.30 sec)
...
✔ Suite "KeyBinding and Hotkey configuration" passed after 0.046 seconds.
✔ Suite "Lua configuration loading" passed after 0.049 seconds.
✔ Suite "Floating window defect fixes D1-D5" passed after 0.175 seconds.
✔ Suite "Layout pass skips unchanged windows" passed after 0.170 seconds.
✔ Suite "SpoolKit Unified Window Model Tests" passed after 0.207 seconds.
✔ Suite "Window filter presets" passed after 0.211 seconds.
✔ Test run with 282 tests in 22 suites passed after 0.211 seconds.
```

## 9. `git status --porcelain`

```text
(empty)
```

## 10. commit SHA

```text
f54b89a917c42b0029f0b6aa05af2172d6cecefa
```

## 11. `git diff --name-only c177ad60ec23aac463664213efdfc1a9ec4f28a1..HEAD`

```text
Sources/SpoolCore/GlobalHotkeyManager.swift
Sources/SpoolKit/Config/KeyBinding.swift
Sources/SpoolKit/Config/LuaConfigFile.swift
Sources/SpoolKit/Config/LuaRuntime.swift
Tests/SpoolKitTests/KeyBindingTests.swift
```

## 12. 真机验证记录

1. 确认 `~/.config/spool/init.lua` 存在，大小为 2380 字节，包含完整的 `keys = { ... 12 项 ... }` 配置。
2. 运行 `swift run spool config check` 验证用户真实配置文件，输出 `ok`，返回状态码 0。
