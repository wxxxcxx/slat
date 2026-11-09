# L6b（配置接线到 AppDelegate）A/B 双版审核与裁决报告

## 1. 一句话裁决

**采纳 A 版（`9064af6`），打回 B 版（`e2931cb`）**：A 版通过参数显式传递绑定列表，无状态污染与时间耦合，编译期类型安全，真实验证可信且所有权论证完整；B 版增加了无用的可空存储属性，`if let` 掩盖了失败，且注释中存在严重事实错误（误称未绑定会回退到 default.lua，实际为空）。

---

## 2. 每版缺陷清单

### A 版（`9064af6`）缺陷清单

| 序号 | 文件:行 | 证据 | 严重度 | 说明 |
| :--- | :--- | :--- | :--- | :--- |
| 1 | `Sources/SpoolApp/AppDelegate.swift:34` | `// Read ~/.config/spool/config.json once at startup; no hot reload.` | **低**（代码注释过时） | Spool 已在 L6 阶段切换为 `init.lua`，该行注释仍指向旧格式 `config.json`，未同步清理。 |

### B 版（`e2931cb`）缺陷清单

| 序号 | 文件:行 | 证据 | 严重度 | 说明 |
| :--- | :--- | :--- | :--- | :--- |
| 1 | `Sources/SpoolApp/AppDelegate.swift:21` | `private var config: LayoutConfig?` | **中**（坏味道：不必要的对象状态与时间耦合） | 将启动单次使用的局部数据提升为类常驻属性，违反 SRP；若其他方法在赋值前调用将遇到非预期 nil。 |
| 2 | `Sources/SpoolApp/AppDelegate.swift:344-346` | `if let config = self.config { hotkeys.setBindings(config.keyBindings) }` | **中**（错误掩盖 / 静默死代码） | 若 `self.config` 为 nil，静默跳过绑定安装并直接启动 hotkeys，导致全局快捷键静默完全失效而不报任何警告。 |
| 3 | `Sources/SpoolApp/AppDelegate.swift:341-343` | `The guard keeps the built-in default behaviour (bindings come from the bundled default.lua) when the configuration somehow never reached us.` | **高**（注释事实严重错误与误导） | 事实错误：`GlobalHotkeyManager.bindingTable` 初始值为 `KeyBindingTable.empty`（空绑定）。若不调 `setBindings`，根本不会回退到 `default.lua` 的 12 条绑定，而是零绑定（`(none)`）。 |
| 4 | 交付件 | 缺少 `/tmp/report-l6b-b.md` 与 commit body | **中**（任务规格违规） | 未按任务书要求提交报告，未提供所有权问题的分析与论证证据。 |

---

## 3. 8 个攻击点逐条结论

### 1. 参数传递 vs 存储属性，哪个更好？
- **结论**：**A 的参数传递显著更好**。
- **依据与分析**：
  - 依据 `AGENTS.md §1.1` 的 SRP（类的大小看职责，不看行数）与 Fowler 的 Feature Envy / Inappropriate Intimacy：`AppDelegate` 的职责是应用生命周期协调，而不是配置仓库。
  - `LayoutConfig` 仅在 `applicationDidFinishLaunching` 初始化阶段被消费：`TilingCoordinator` 内部已自持 `public var config: LayoutConfig`，`GlobalHotkeyManager` 内部自持 `KeyBindingTable`。
  - B 增加的 `private var config: LayoutConfig?` 属于无用常驻状态，并引入了时间耦合（初始化前与初始化后的状态不一致）。
  - 失败模式对比：A 的 `setupGlobalHotkeys(bindings: [KeyBinding])` 在编译期强约束必须传入非可选数组，类型安全；B 的 `if let` 在属性为 nil 时直接吞掉异常，导致快捷键静默全灭。

### 2. `LayoutConfig.load()` 的调用次数
- **结论**：**两版平局，均严格调用 1 次**。
- **依据与分析**：
  - `git grep -n "LayoutConfig.load" Sources/SpoolApp/` 证实：
    - A：在 `applicationDidFinishLaunching` 开头调用 1 次（line 28），coordinator 与 hotkeys 均复用该局部变量。
    - B：在 `applicationDidFinishLaunching` 开头调用 1 次（line 31），coordinator 复用局部变量，hotkeys 从属性读取。
  - 均未出现重复加载，不会产生多余的 `LuaRuntime` 实例或重复输出 legacy 提示。

### 3. A 的注释是否过时
- **结论**：**A 的注释过时未清理；B 准确清理了该处注释**。
- **依据与分析**：
  - A 的 `AppDelegate.swift:34` 保留了旧的 `// Read ~/.config/spool/config.json once at startup; no hot reload.`。
  - B 将其替换为清晰指向 `~/.config/spool/init.lua` 且阐明避免重复加载 LuaRuntime 的注释。此点 B 优于 A。

### 4. B 的 `if let` 是否掩盖了失败，注释是否误导
- **结论**：**是，B 的 `if let` 掩盖了失败，且注释存在严重事实错误**。
- **依据与分析**：
  - 代码追溯：`GlobalHotkeyManager.swift:55` 定义 `private(set) var bindingTable: KeyBindingTable = .empty`，其初值就是 `bindings: []`。
  - 当 `self.config` 为 nil 时，`setBindings` 被跳过，`bindingTable` 保持全空，按键监听启动后拦截不到任何按键。
  - B 注释宣称「守卫保持了内置默认行为（来自 bundled default.lua）」，完全背离底层实现机制，给维护者造成致命误导。

### 5. 所有权问题的回答质量
- **结论**：**A 论证扎实详尽，B 缺交论证**。
- **依据与分析**：
  - A 在 `/tmp/report-l6b-a.md` 中核实了 `git grep "CGEventTap"`，指明 daemon（`Sources/spool/`）完全不包含事件监听代码，只有 `SpoolApp` 创建 tap；论证了若 daemon 与菜单栏双装 tap 会导致同一按键被处理两次（如焦点左移两格）；得出明确结论：保持现状，由 `SpoolApp` 拥有。
  - B 未提供任务报告，未提交所有权论证依据。

### 6. 真机验证的可信度
- **结论**：**A 的真机日志完全真实有效，绝非硬编码**。
- **依据与分析**：
  - `GlobalHotkeyManager.swift:146` 代码：`print("⌨️ Global hotkeys activated: \(bindingTable.summary)")`。
  - `KeyBindingTable.swift:76-80`：`summary` 为 `bindings.isEmpty ? "(none)" : bindings.map(\.description).joined(separator: ", ")`。
  - 每一项来自 `KeyBinding.description` 即 `"\(chord) (\(action.rawValue))"`。
  - 若 `setBindings` 没调或传入空表，日志必为 `(none)`；A 日志打印出的 12 条绑定完全来自实际解析并注入 table 的实体数据，证实了接线的实际生效。

### 7. 越界检查
- **结论**：**两版均无越界修改**。
- **依据与分析**：
  - `git diff --stat 9ca39d7` 确认两版均仅修改了 `Sources/SpoolApp/AppDelegate.swift`。

### 8. 有没有遗漏的配置消费者
- **结论**：**无遗漏**。
- **依据与分析**：
  - 全局检索 `keyBindings` 与 `LayoutConfig`，消费快捷键配置的仅有 `GlobalHotkeyManager.setBindings(_:)`；`TilingCoordinator` 自行持有 `config`，无其他类需要 `keyBindings`。

---

## 4. 交叉比对与裁决

### 4.1 对比表

| 维度 | A（`9064af6`） | B（`e2931cb`） | 谁更好 | 可追溯依据 |
| :--- | :--- | :--- | :--- | :--- |
| **参数传递 vs 存储属性** | `setupGlobalHotkeys(bindings:)` 参数传递 | `private var config: LayoutConfig?` 存储属性 | **A** | `AGENTS.md §1.1` SRP，消除不必要的对象状态与时间耦合 |
| **`LayoutConfig.load()` 次数** | 1 次（起始处加载并局部复用） | 1 次（起始处加载并存入属性） | **平** | `AppDelegate.swift` 全局检索调用点均为 1 次 |
| **注释是否过时** | 残留 `config.json` 旧注释 | 更新为 `init.lua` 并解释复用原因 | **B** | A 存在微小疏忽，B 注释更新及时 |
| **`if let` 失败模式与注释准确性** | 无 `if let`，编译期非可选保障 | `if let` 吞掉错误，且注释误导称会回退到 default.lua | **A** | `GlobalHotkeyManager.swift:55` 初始绑定表为 `.empty` |
| **所有权论证质量** | 有专属章节，含全局检索与多维度架构推导 | 缺交报告，无体系化论证 | **A** | `/tmp/report-l6b-a.md` 第 1 节 |
| **真机验证可信度** | 提供完整运行日志，源码证实非硬编码输出 | 无真机验证记录 | **A** | `KeyBindingTable.swift` `summary` 动态拼接属性 |
| **越界改动** | 仅改 `AppDelegate.swift`（+6 / -3） | 仅改 `AppDelegate.swift`（+23 / -2） | **平** | `git diff --stat` |

### 4.2 最终裁决
**裁决：采纳 A 版（`9064af6`）**。

### 4.3 回灌清单（A 版改进建议）
在合并 A 版或后续提交中，进行如下微小清理：
1. **清理过时注释**：将 `Sources/SpoolApp/AppDelegate.swift:34` 的 `// Read ~/.config/spool/config.json once at startup; no hot reload.` 更新为 `init.lua`，建议参考 B 版改为：
   ```swift
   // Read ~/.config/spool/init.lua exactly once at startup; no hot reload.
   // Both TilingCoordinator and GlobalHotkeyManager share this config.
   ```

### 4.4 打回清单（B 版问题）
1. 移除 `private var config: LayoutConfig?`，改用局部参数传递。
2. 纠正注释中关于「回退到 bundled default.lua」的事实错误。
3. 补齐所有权论证分析。

---

## 5. 编译与测试验证记录

### A 版（`l6b-a`）
- `swift build`：
  ```
  Building for debugging...
  [2 / 19]
  Build complete! (0.38 sec)
  ```
- `swift test` 尾部输出：
  ```
  ✔ Test "Window enumerator queries unified Window list" passed after 0.181 seconds.
  ✔ Test "SpoolKit top-level facade with unified Window" passed after 0.181 seconds.
  ✔ Suite "SpoolKit Unified Window Model Tests" passed after 0.184 seconds.
  ✔ Test "the wider enumeration still applies the size floor" passed after 0.183 seconds.
  ✔ Test "the wider enumeration never returns a window the narrow one lacks" passed after 0.187 seconds.
  ✔ Suite "Window filter presets" passed after 0.189 seconds.
  ✔ Test "R1 (Bug 1): forget focused float falls back to surviving float when tree is empty" passed after 0.196 seconds.
  ✔ Suite "Floating window defect fixes D1-D5" passed after 0.198 seconds.
  ✔ Test "an infinite loop is aborted by the wall-clock budget" passed after 0.204 seconds.
  ✔ Suite "Lua runtime" passed after 0.206 seconds.
  ✔ Test "WindowFacts reads the three fields classification uses" passed after 3.053 seconds.
  ✔ Suite "Floating window classification" passed after 3.054 seconds.
  ✔ Test run with 295 tests in 22 suites passed after 3.054 seconds.
  ```

### B 版（`l6b-b`）
- `swift build`：
  ```
  Building for debugging...
  [2 / 19]
  Build complete! (0.37 sec)
  ```
- `swift test` 尾部输出：
  ```
  ✔ Test "dropping a proxy, hiding all proxies and discarding all proxies drop the records" passed after 0.160 seconds.
  ✔ Test "snapshot proxy: same proxyRect but a different offscreenRect applies" passed after 0.160 seconds.
  ✔ Test "an unreadable live frame is not evidence that the window is in place" passed after 0.160 seconds.
  ✔ Test "a parked window resized by the snapshot worker still skips" passed after 0.160 seconds.
  ✔ Test "proxy -> normal applies" passed after 0.160 seconds.
  ✔ Suite "Layout pass skips unchanged windows" passed after 0.208 seconds.
  ✔ Test "an infinite loop is aborted by the wall-clock budget" passed after 0.217 seconds.
  ✔ Suite "Lua runtime" passed after 0.218 seconds.
  ✔ Test "WindowFacts reads the three fields classification uses" passed after 3.058 seconds.
  ✔ Suite "Floating window classification" passed after 3.059 seconds.
  ✔ Test run with 295 tests in 22 suites passed after 3.059 seconds.
  ```

---

## 6. 三条 `git status --porcelain` 验证

```sh
# 1. 主工作目录 (/Users/W/Workspace/Personal/spool)
$ git -C /Users/W/Workspace/Personal/spool status --porcelain
(clean, empty output)

# 2. A 版工作树 (/Users/W/.orca/workspaces/spool/l6b-a)
$ git -C /Users/W/.orca/workspaces/spool/l6b-a status --porcelain
(clean, empty output)

# 3. B 版工作树 (/Users/W/.orca/workspaces/spool/l6b-b)
$ git -C /Users/W/.orca/workspaces/spool/l6b-b status --porcelain
(clean, empty output)
```

---

## 7. 不确定的地方

- 无。两版差异集中在 `AppDelegate.swift`（9 行 vs 22 行），所有相关代码逻辑、调用链路、日志生成与边界条件均已 100% 静态与动态溯源查清。
