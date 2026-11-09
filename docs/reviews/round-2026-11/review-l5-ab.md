# L5 审核与裁决报告：`spool config` 四子命令（A/B 双版）

## 1. 一句话裁决

**裁决采纳 B 版（`e8e2422`），打回 A 版（`4b5f200`），并从 A 版回灌 3 项特性（M3 闭包依赖注入防守、`args.count == 1` 严格参数校验、`userConfigPath` 门面属性）。**

---

## 2. 每版缺陷清单

### 2.1 A 版（`4b5f200`）缺陷清单

| 编号 | 位置 (`文件:行`) | 缺陷现象与证据 | 严重度 |
| :--- | :--- | :--- | :--- |
| A-D1 | `Sources/spool/main.swift:391` | **诊断信息丢失文件路径**：Lua 语法错误与类型错误时，直接打印 `spool: \(reason)\n`。实测输出 `spool: config.lua:1: unexpected symbol near '='`，完全丢失了待查配置文件路径 `~/.config/spool/init.lua`，用户无法定位文件。 | **P1 (高)** |
| A-D2 | `Sources/spool/main.swift:401-404` | **reset 成功后丢失备份路径反馈**：`ConfigFileOperations.reset()` 虽返回了包含 `backupPath` 的 `ResetResult`，但 `main.swift` 仅打印 `✅ Reset \(result.targetPath) from the bundled default`，完全吞掉了备份路径，用户不知道旧配置被备份到了何处。 | **P2 (中)** |
| A-D3 | `Sources/SpoolKit/ConfigFileOperations.swift:147` | **架构倒错（违反 SRP）**：只读方法 `show()` 声明抛出 `ResetError.bundledDefaultMissing`。只读命令耦合破坏性重置模块错误，语义荒谬且增加调用方心智负担（Fowler Divergent Change / Martin SRP）。 | **P2 (中)** |
| A-D4 | `Sources/SpoolKit/ConfigFileOperations.swift:122-124` | **非原子性备份覆盖风险**：覆盖已有 `.bak` 文件时，先调用 `removeItem(atPath:)` 再调用 `copyItem(atPath:toPath:)`。若在此间发生 I/O 异常或崩溃，原 `.bak` 已被删除但新备份未建立，存在丢失备份窗口。 | **P2 (中)** |
| A-D5 | `Sources/spool/main.swift:383-424` | **散弹式错误处理（Shotgun Surgery / 代码冗余）**：未遵循 `CustomStringConvertible`，在 `main.swift` 中手动写了 2 组嵌套 `switch error`，重复编写 8 处 `FileHandle.standardError.write(...)`，维护脆弱。 | **P3 (低)** |

### 2.2 B 版（`e8e2422`）缺陷清单

| 编号 | 位置 (`文件:行`) | 缺陷现象与证据 | 严重度 |
| :--- | :--- | :--- | :--- |
| B-D1 | `Sources/SpoolKit/ConfigFileOperations.swift:135` & `Tests/SpoolKitTests/ConfigFileOperationsTests.swift:108` | **M3 变异防守盲区（测试全绿）**：`reset` 的默认文本注入参数设计为 `bundledDefaultText: String? = nil`，`nil` 语义被绑定为「使用内置默认」，导致无法通过参数模拟「内置默认资源缺失/损坏」场景。变异测试 M3（资源缺失退化为空字符串写入）下，B 版测试全部通过（全绿），缺乏 A 版 `bundleSource: () -> String?` 闭包注入测试保护。 | **P2 (中)** |
| B-D2 | `Sources/spool/main.swift:377` | **缺乏参数数量严格校验**：仅检查 `guard let subcommand = args.first else`，未检查 `args.count == 1`。运行 `spool config path extra_arg` 时不会打印 usage 报错退出，而是静默忽略多余参数。 | **P3 (低)** |
| B-D3 | `Sources/SpoolKit/ConfigFileOperations.swift` (缺失) | **缺少门面路径属性**：A 版在 `ConfigFileOperations` 暴露了静态属性 `userConfigPath` 转发给 `LayoutConfig.userConfigPath`，B 版未提供，导致调用方需跨类型感知 `LayoutConfig`。 | **P3 (低)** |

---

## 3. 8 个攻击点逐条结论（逐版核实）

### 1. `config check` 是否真的不创建文件
- **A 版**：
  - 代码位置：`Sources/SpoolKit/ConfigFileOperations.swift:65-88`。
  - 实现路径：调用前通过 `FileManager.default.fileExists(atPath: path)` 防护，读取后调用纯内存求值方法 `LayoutConfig.parseLua(source, chunkName: "config.lua")`，未调用会创建文件的 `LayoutConfig.load(from:)`。
  - 实测探测：编译独立测试二进制 `/tmp/probe-a`，向 `check(at:)` 传入不存在路径 `/tmp/probe-target-a-<UUID>.lua`：
    - 调用前 `exists = false`
    - 抛出 `CheckError.fileNotFound(path: ...)`
    - 调用后 `exists = false`
  - 结论：**合规，不创建文件**。
- **B 版**：
  - 代码位置：`Sources/SpoolKit/ConfigFileOperations.swift:85-104`。
  - 实现路径：调用前通过 `FileManager.default.fileExists(atPath: path)` 防护，读取后调用 `LayoutConfig.parseLua(source, chunkName: "config.lua")`。
  - 实测探测：编译独立测试二进制 `/tmp/probe-b`，向 `check(at:)` 传入不存在路径 `/tmp/probe-target-b-<UUID>.lua`：
    - 调用前 `exists = false`
    - 抛出 `ConfigFileError.missingFile(path: ...)`
    - 调用后 `exists = false`
  - 结论：**合规，不创建文件**。

### 2. `config reset` 的备份语义
- **目标 `.bak` 已存在时，是覆盖还是报错？**
  - **A 版** (`ConfigFileOperations.swift:120-125`)：存在则先 `removeItem(atPath: resolvedBackupPath)` 后 `copyItem`，实现覆盖。但非原子操作。
  - **B 版** (`ConfigFileOperations.swift:147-152`)：使用 `Data(contentsOf:).write(to: destination, options: .atomic)`，直接原子覆盖已有 `.bak`，无中间删除空隙。
  - 结论：两版均实现覆盖，**B 版原子写入更稳健**。
- **备份失败时会不会已经把 `init.lua` 写坏？**
  - **A 版** (`ConfigFileOperations.swift:118-138`)：第 118 行先执行备份，若失败直接 `throw ResetError.backupFailed`，此时尚未触碰第 138 行的目标写入。未写坏。
  - **B 版** (`ConfigFileOperations.swift:145-166`)：第 145 行先执行备份，若失败直接 `throw ConfigFileError.backupFailed`，此时尚未触碰第 166 行的目标写入。未写坏。
  - 结论：两版顺序均正确，**均先备份后写文件**。
- **内置默认取不到时会不会把 `init.lua` 清空？**
  - **A 版** (`ConfigFileOperations.swift:110-112`)：在函数入口处第一行 `guard let defaultContent = bundleSource()`，取不到直接 `throw ResetError.bundledDefaultMissing`，不触碰任何磁盘文件。
  - **B 版** (`ConfigFileOperations.swift:140`)：在函数入口处第一行 `let defaultText = try bundledDefaultText ?? bundledDefault()`，取不到直接抛出 `ConfigFileError.missingBundledDefault`，不触碰任何磁盘文件。
  - 结论：两版**均在一切磁盘操作前完成默认内容解析**，规格严格满足。

### 3. `check` 对操作者当前的新格式配置返回什么
- 操作者当前文件：`/Users/W/.config/spool/init.lua`（2380 字节，新格式）。
- 实测执行命令：
  - A 版：`/Users/W/.orca/workspaces/spool/lua-config-cli-a/.build/debug/spool config check`
    - 输出：`ok`
    - 退出码：`0`
  - B 版：`/Users/W/.orca/workspaces/spool/lua-config-cli-b/.build/debug/spool config check`
    - 输出：`ok`
    - 退出码：`0`
- 结论：两版**均成功通过求值，与 `LayoutConfig.load` 语义完全一致**。

### 4. 错误信息是否可诊断
测试 3 种失败场景（文件不存在、语法错误、类型不符），实测两版 `stderr` 输出：
- **场景 1：文件不存在**
  - A 版：`spool: no config file at /tmp/missing.lua`（包含路径）
  - B 版：`spool: no config file at /tmp/missing.lua`（包含路径）
- **场景 2：语法错误 (`gap = =`)**
  - A 版：`spool: config.lua:1: unexpected symbol near '='`（**严重缺陷：无文件路径**，仅有 chunkName）
  - B 版：`spool: config error at /tmp/syntax.lua: config.lua:1: unexpected symbol near '='`（**包含绝对路径 + Lua 语法报错定位**）
- **场景 3：字段类型不符 (`gap = 'wide'`)**
  - A 版：`spool: config.lua: global 'gap' is string, expected a number`（**缺陷：无文件路径**）
  - B 版：`spool: config error at /tmp/type.lua: config.lua: global 'gap' is string, expected a number`（**包含绝对路径 + 字段类型诊断**）
- 结论：**B 版完胜**。A 版在配置文件格式出错时丢弃了路径信息，用户排错体验差。

### 5. `A` 的双嵌套错误枚举 vs `B` 的单一 `ConfigFileError`
- **判据来源**：`AGENTS.md §1.1` 中 Fowler Divergent Change（发散式变化）与 Martin SRP（单一职责原则）。
- **分析**：
  - A 版拆分为 `CheckError` 与 `ResetError`，看似隔离，但在 `show()` 上破功：`show()` 强行抛出 `ResetError.bundledDefaultMissing`，将只读展示命令与破坏性重置命令耦合在同一错误域，直接违反 SRP（职责未分离）。同时，在 `main.swift` 中由于缺乏统一协议抽象，导致发散式重复编写匹配逻辑（Divergent Change）。
  - B 版提炼为单一领域错误 `ConfigFileError: CustomStringConvertible`。统一承载 `SpoolKit` 中配置文件的文件系统级错误。统一实现了带有路径信息的 `description`，使调用方通过单一的 `printConfigError` 即可抗腐化演进。
- 结论：**B 版设计更健康抗腐化**。

### 6. `main.swift` 的分发是否与既有风格一致
- 对比基线 `handleSwap` / `handleLayout` / `handleMove`：
  - `handleLayout` 采用 `args.count == 1` 防御，A 版 `guard let sub = args.first, args.count == 1` 对齐了这一点；B 版未校验 `args.count == 1`（略有遗漏）。
  - 错误与标准流：B 版抽取 `printConfigError` 集中将带有 `spool: ` 前缀的诊断打到 `stderr`，而 A 版直接在每个分支粘贴 `FileHandle.standardError.write` 达 8 次之多，违背既有简洁风格。
  - `show` 命令流保真：B 版直接写入标准输出流 `FileHandle.standardOutput.write(Data(...))`，确保资源文件字节级无额外回车追加；A 版使用 `print(content, terminator: ...)`。
  - 成功反馈：B 版在 `reset` 时打印了备份路径 `Previous config backed up to \(backupPath)`，而 A 版遗漏。
- 结论：**B 版整体更符合整体风格与健壮性规范**（A 版的参数数量防护作为回灌项）。

### 7. 测试是否真的守住「check 不创建文件」和「reset 一定备份」
- 变异测试（M1–M3）实测验证（详见第 5 节）：
  - **M1 (check 走 load)**：两版均精准变红（A 挂 2 条测试，B 挂 3 条测试）。
  - **M2 (reset 删备份)**：两版均精准变红（A 挂 1 条测试，B 挂 3 条测试）。
  - **M3 (reset 默认取不到时仍写空)**：A 版红 1 条测试；B 版**全绿（盲区）**。
- 结论：**M1、M2 两版均严格守住；M3 仅 A 版守住，B 版存在测试盲区**。

### 8. 越界检查
- Git 变更文件核对：
  - A 版（`git diff --stat 1afbfe6 4b5f200`）：
    - `Sources/SpoolKit/ConfigFileOperations.swift` (+152)
    - `Sources/spool/main.swift` (+85)
    - `Tests/SpoolKitTests/ConfigFileOperationsTests.swift` (+193)
    - 合计：3 文件，+430 行。
  - B 版（`git diff --stat 1afbfe6 e8e2422`）：
    - `Sources/SpoolKit/ConfigFileOperations.swift` (+188)
    - `Sources/spool/main.swift` (+91)
    - `Tests/SpoolKitTests/ConfigFileOperationsTests.swift` (+211)
    - 合计：3 文件，+490 行。
- 结论：两版**均未发生越界改动**，改动完全局限在指定的 3 个文件。

---

## 4. 交叉比对与裁决

### 4.1 交叉比对表

| 维度 | A (`4b5f200`) | B (`e8e2422`) | 谁更好 | 可追溯依据 |
| :--- | :--- | :--- | :--- | :--- |
| **`check` 不创建文件（实测）** | 探针测试确认不创建，走 `parseLua` | 探针测试确认不创建，走 `parseLua` | **平手** | `/tmp/probe-a` & `/tmp/probe-b` 实测通过 |
| **`reset` 备份语义** | 非原子覆盖（remove+copy）；CLI 吞备份路径 | 原子覆盖写入；CLI 打印备份路径 | **B** | `ConfigFileOperations.swift:150` vs A:122 |
| **`check` 对操作者配置结果** | `ok` (exit 0) | `ok` (exit 0) | **平手** | 实测读取 2380 字节新配置均正确解析 |
| **错误信息可诊断性** | 语法/类型错误丢失配置路径 | 绝对路径 + 行号 + 详细原因 | **B** | 实测 probe-errors stderr 输出对比 |
| **错误类型形态** | 双枚举，`show` 抛 `ResetError` 倒错 | 单一枚举，统一 `CustomStringConvertible` | **B** | `AGENTS.md §1.1` Fowler / Martin SRP |
| **`main.swift` 风格一致性** | 校验 `count == 1`；但重复 8 处 stderr 写入 | 抽取 `printConfigError`；字节流输出；反馈完整 | **B** | `main.swift` 结构整洁度与 DRY 原则 |
| **测试强度（M1–M3）** | M1/M2 守住；M3 有注入测试守住 | M1/M2 守卫更严密；M3 缺乏注入导致盲区全绿 | **A** | `/tmp` 副本变异测试实测数据 |
| **越界改动** | 仅改动 3 个目标文件 | 仅改动 3 个目标文件 | **平手** | `git diff --stat 1afbfe6` 比对 |
| **整体完备性** | 遗漏备份路径打印与路径诊断 | 遗漏 M3 闭包注入与 `count == 1` 检查 | **B** | 架构质量与用户可用性权衡 |

### 4.2 裁决结论
**采纳版本：B 版本（`e8e2422`）。**

**裁决理由**：
B 版在诊断能力（带文件路径）、备份原子性（`atomic write` 无竞态空隙）、CLI 反馈完整性（明确告知备份位置）以及核心错误类型的架构设计（符合 SRP，实现 `CustomStringConvertible`）上全方位占优。B 版仅有的两处短板（M3 缺乏闭包注入导致测试全绿、`main.swift` 未做 `args.count == 1` 限制）均属于容易修复的纯增量项，回灌成本极低；而 A 版的核心错误抽象与路径丢失缺陷属于结构性问题，难以直接作为基线。

---

### 4.3 回灌清单（从 A 回灌到 B）

1. **回灌 `bundleSource` 闭包依赖注入（修复 B-D1）**：
   - 将 `ConfigFileOperations.reset` 与 `bundledDefault` 签名增加 `bundleSource: () -> String? = BundledDefaultConfig.text` 闭包参数（替换单纯的 `bundledDefaultText: String?`）。
   - 将 A 版针对 `bundleSource: { nil }` 的测试用例移植到 B 版测试套件中，彻底消除 M3 变异盲区。
2. **回灌 `args.count == 1` 严格参数数量校验（修复 B-D2）**：
   - 在 `Sources/spool/main.swift` 的 `handleConfig` 中，将 `guard let subcommand = args.first else` 改为 `guard let subcommand = args.first, args.count == 1 else`。
3. **回灌 `userConfigPath` 便捷属性（修复 B-D3）**：
   - 在 `ConfigFileOperations` 中补充 `public static var userConfigPath: String { LayoutConfig.userConfigPath }`。

---

### 4.4 打回清单（A 版若要重新竞争所需整改项）

1. 必须修复语法错误与类型错误中的路径丢失缺陷，将 `path` 注入到诊断消息中。
2. 消除 `show()` 抛出 `ResetError.bundledDefaultMissing` 的设计倒错。
3. 实现 `CustomStringConvertible`，并在 `main.swift` 中抽取公共 `printConfigError`，移除 8 处重复的 `FileHandle.standardError.write`。
4. 在 `spool config reset` 成功后打印备份路径。
5. 将 `removeItem` + `copyItem` 重构为基于 `Data.write(options: .atomic)` 的原子写入。

---

## 5. 变异测试表（M1–M3）

在 `/tmp/mut-a` 与 `/tmp/mut-b` 独立隔离副本中实测结果：

| 变异项 | 变异操作 | A 版测试表现 | B 版测试表现 | 结论 |
| :--- | :--- | :--- | :--- | :--- |
| **M1** | `check` 内部调用 `LayoutConfig.load(from: path)` 代替纯求值（缺文件自动创建） | **变红（2 条挂掉）**：<br>1. `check on a non-existent file fails and does not create any file`<br>2. `check succeeds for valid config and fails for invalid config without altering file` | **变红（3 条挂掉）**：<br>1. `check never creates the file it is asked about`<br>2. `check reports a missing file with the path in the message`<br>3. `check rejects a syntax error and a wrong field type` | 两版均能强力拦截该语义破坏。<br>B 版断言覆盖度更细致。 |
| **M2** | 注释/删除 `reset` 中的备份执行逻辑（不生成 `.bak`） | **变红（1 条挂掉）**：<br>1. `reset when init.lua exists creates .bak containing original content and overwrites stale .bak` | **变红（3 条挂掉）**：<br>1. `reset backs up an existing config, and the backup holds the original bytes`<br>2. `reset overwrites a stale .bak instead of refusing to back up`<br>3. `reset without the bundled default touches nothing` | 两版均能拦截。<br>B 版对旧备份覆盖与异常阻止的断言更丰富。 |
| **M3** | 内置默认资源缺失/nil 时，`reset` 仍写入空内容 | **变红（1 条挂掉）**：<br>1. `show returns exact BundledDefaultConfig text and fails if missing` | **全绿（0 条挂掉，防守盲区）**：<br>因 B 版使用 `bundledDefaultText: String? = nil`，`nil` 默认 fallback 到真实 bundle，且测试未注入空/异常 bundle，导致测试未能拦截。 | **A 版胜出**。<br>B 版存在该测试盲区，必须作为首要回灌项。 |

---

## 6. 构建与测试结果（尾部输出）

### 6.1 A 版（`4b5f200`）
- **`swift build` 尾部**：
  ```text
  Building for debugging...
  [1 / 1]
  Build complete! (0.35 sec)
  ```
- **`swift test` 尾部**：
  ```text
  ✔ Test "the wider enumeration never returns a window the narrow one lacks" passed after 0.203 seconds.
  ✔ Suite "Window filter presets" passed after 0.204 seconds.
  ✔ Test "an infinite loop is aborted by the wall-clock budget" passed after 0.209 seconds.
  ✔ Suite "Lua runtime" passed after 0.210 seconds.
  ✔ Test run with 248 tests in 20 suites passed after 0.210 seconds.
  ```

### 6.2 B 版（`e8e2422`）
- **`swift build` 尾部**：
  ```text
  Building for debugging...
  Build complete! (0.21 sec)
  ```
- **`swift test` 尾部**：
  ```text
  ✔ Suite "SpoolKit Unified Window Model Tests" passed after 0.211 seconds.
  ✔ Test "the wider enumeration still applies the size floor" passed after 0.209 seconds.
  ✔ Test "the wider enumeration never returns a window the narrow one lacks" passed after 0.209 seconds.
  ✔ Suite "Window filter presets" passed after 0.211 seconds.
  ✔ Test run with 252 tests in 20 suites passed after 0.211 seconds.
  ```

---

## 7. 仓库 Git 状态（`git status --porcelain`）

三个工作树全部保持 100% 只读纯净：

1. **主工作目录 (`/Users/W/Workspace/Personal/spool`)**：
   ```text
   (clean)
   ```
2. **A 版 worktree (`/Users/W/.orca/workspaces/spool/lua-config-cli-a`)**：
   ```text
   (clean)
   ```
3. **B 版 worktree (`/Users/W/.orca/workspaces/spool/lua-config-cli-b`)**：
   ```text
   (clean)
   ```

---

## 8. 不确定的地方

1. **操作者配置求值环境**：当前测试证实操作者的 `~/.config/spool/init.lua` 在 A/B 两版中直接 `check` 均输出 `ok`。但由于只读铁律要求，未对其测试真实的 `reset` 交互；`reset` 行为完全由 `/tmp` 下的单元测试及探针程序验证。
2. **多余参数处理的产品偏好**：B 版仅根据 `args.first` 分发子命令而忽略后续多余参数（例如 `spool config path extra` 会成功打印 path 并退出 0）；A 版要求 `args.count == 1`。本报告推荐回灌 A 版的严格模式以对齐 `handleLayout` 的既有惯例。
