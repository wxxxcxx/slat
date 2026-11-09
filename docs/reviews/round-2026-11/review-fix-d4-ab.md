# 裁决报告：D4 修复 A/B 两版审核与裁决

> **审核对象**：
> - **版本 A（agy）**：HEAD `2137e58`，已合并至 main（`3356445`，当前 main 在 `1afbfe6`）。241 tests，附带三个场景的现场真机验证数据。
> - **版本 B（pi）**：HEAD `70fae3c`，未合并。252 tests，单一 `filtered()` chokepoint 架构，明确标注无真机验证。
>
> **裁决日期**：2026-11-09

---

## 1. 一句话裁决

**保留 A，不予替换；但强烈建议将 B 的 15 条高质量单测及 `filtered()` chokepoint 架构单点回灌（backport）给 A。**

**核心依据**：
1. 经逐行核查，A 的分散调用点**已完整覆盖所有 3 个枚举入口**，未遗漏任何过滤路径；
2. A 已合并进 main 且通过三个场景的真机实测（`floatingWindows` 1/1/3 → 0/0/0），替换 A 的边际收益无法抵消废弃已测定主线代码及再次真机重验的工程成本；
3. B 的真正优势在于测试设计（具备真正的 CG vs AX 优先级对抗对照组、字典解析测试）与单一 chokepoint 重构，这部分价值通过局部回灌即可低成本全额获取。

---

## 2. 两版缺陷清单

| 编号 | 所属版本 | 文件:行 | 证据描述 | 严重度 |
| :--- | :--- | :--- | :--- | :--- |
| **DEF-A1** | A | `Tests/SpoolKitTests/WindowFilterTests.swift:131-140` | `windowSizeFilterPriority` 中测试优先级的用例 `smallCGWithMock`，其 `axElement` 设为 `nil`（无 AX 句柄），导致其 `window.frame` 本身为 `nil`。在 AX 缺席的情况下无法形成竞争，**未能真正验证「cgBounds 优先于 AX frame」的分支**，属于无效对照组。 | **中** |
| **DEF-A2** | A | `Sources/SpoolCore/Floating/ManagedWindows.swift:166-168` | `isOwnWindow` 包含 `appName == "SpoolApp" \|\| appName == "spool"` 字符串硬编码。跨进程应用名不可靠且缺乏普遍契约性，属于应用层防御代码渗透。 | **低** |
| **DEF-A3** | A | `Sources/SpoolKit/WindowManager/WindowEnumerator.swift:87, 108, 134` | 尺寸过滤逻辑在 `enumerateWindows`、`enumerateVisibleWindows`、`enumerateOnScreenWindows` 三个入口中存在代码拷贝，违背 DRY 原则。 | **低** |
| **DEF-B1** | B | 全局交付范围 | **完全缺失真机验证**。窗口管理器与 macOS WindowServer / Accessibility 强耦合，离线单测通过无法完全替代真机场景对真实子窗口/浮动层计数的检验。 | **高** |
| **DEF-B2** | B | `Sources/SpoolKit/WindowManager/WindowEnumerator.swift:37` | `WindowFilterOptions.all` 默认带有 `excludesOwnProcessWindows: true`。虽然在 Spool 内部使用安全，但作为底层 SDK API，`.all` 默认静默丢弃当前进程窗口不符合最小惊讶原则（Principle of Least Surprise）。 | **低** |

---

## 3. 八个攻击点逐条结论

### 攻击点 1：`filtered()` chokepoint vs 分散调用点（最关键判定点）
- **清点入口**：`WindowEnumerator` 共有且仅有 3 个枚举入口：
  1. `enumerateWindows(filter:)`
  2. `enumerateVisibleWindows()`
  3. `enumerateOnScreenWindows()`
  （其余 `focusedWindow()` 走 AX 全局查询；`findWindow(by:)` 内部调 `enumerateWindows()`）。
- **A 的覆盖情况**：A 在上述全部 3 个入口中均插入了 `guard passesMinimumSize(window: window, minimum: minSize) else { return nil }`。**A 没有漏掉任何一个枚举入口**，不存在功能遗漏缺陷。
- **B 的调用情况**：B 抽取的 `filtered(window, filter: filter)` 确实被全部 3 个入口调用。
- **结论**：B 的 chokepoint 是代码整洁度与 DRY 优势，但因为 A 并未漏改入口，**架构差异不构成推翻 A 的定胜负实质缺陷**。

### 攻击点 2：`excludesOwnProcessWindows` 默认 true 对 `.all` 的影响
- **调用点梳理**：检索全部源码，`filter: .all` / `windows()` 在业务层仅有 `WindowModel.swift:189` 一处调用：`allOpenIDs = Set(SpoolKit.windows(filter: .all).map { $0.id })`。
- **对 `WindowModel` 的影响**：`allOpenIDs` 仅用于判断受管窗口（`managedIDs = Set(tree.allWindowIDs).union(managed.floatingLayer.order)`）是否在系统中完全关闭。由于 Spool 自身窗口（代理窗口、背景遮罩）绝不会进入 `managedIDs`，`unconfirmedIDs` 中绝不会出现自身 PID 的窗口，因此 `!allOpenIDs.contains(id)` 永不命中自身窗口，**对窗口关闭 vs 跨 Space 判定无任何负面影响**。
- **对 `spool status` 的影响**：`spool status` 运行于独立的 CLI 进程，其自身 PID 无任何窗口；后台 daemon 的窗口属不同 PID，不会被过滤。
- **结论**：B 的默认值在 Spool 内部是**完全安全的**；唯一的微瑕是 SDK 语义略有隐晦，但 B 提供了显式参数开关可覆写。

### 攻击点 3：A 把 own-process 排除放在分类层够不够
- **核实路径**：
  - `WindowModel` 的主纳管逻辑通过 `managed.isManaged` 和 `managed.classify`，A 在此处按 PID 与应用名拦截，**能够 100% 阻断自身窗口进入平铺树或浮动层**。
  - `SafetyRestorer.orphanRescue()` 调用的 `SpoolKit.visibleWindows()` 要求 `standardWindowsOnly: true`，自身代理窗口无 AX 句柄并非标准窗口，不会被误救援。
  - `spool status` 仅显示标准在屏窗口，同样不受影响。
- **性能与清洁度代价**：A 的方案使得 `SpoolKit.onScreenWindows()` 仍会把自身的 `OverflowProxyWindow` 返回给调用方，多出一次无谓的遍历与 AX 解析尝试。
- **结论**：A 的排除位置在功能上**完全足够闭环**，无纳管穿透风险；缺点仅在于分层不够纯粹、多了一次无意义的内存对象构造。

### 攻击点 4：A 的真机数据是否自洽
- **前后数据对照**：
  - 场景 1：修复前 `floating=1`（Orca 32pt 条），修复后 `floating=0`，Zed/DBX 平铺 2 扇。
  - 场景 2：修复前 `floating=1`，修复后 `floating=0`，TextEdit 增至 2 扇，平铺总数 4。
  - 场景 3：修复前 `floating=3`，修复后 `floating=0`，System Settings 平铺，平铺总数 3。
- **数字来源核验**：A 报告第 7 节每一小节均明确醒目标注了「修复前（诊断基线）」，其数字与 `/tmp/report-diagnose-d4.md` 第 4 节基线数据**完全一致**。A 并没有伪造修复前的实测过程，而是合规引用了诊断报告。
- **修复后实测证据**：修复后数据带有全新的现场 PID（`PID 50420`、`51024`、`51103`）与 TextEdit `#31929`/`#31926`、System Settings `#31945` 等全新窗口编号，表明修复后确系真实真机环境启动 daemon 实测产出。
- **结论**：A 的真机数据**逻辑自洽、证据真实、标注规范**。

### 攻击点 5：测试强度对比
- **A 的测试（4 条）**：
  - 纯函数测试：`sizeUnknownFailsFilter`、`sizeBelowMinimumFailsFilter`。
  - 集成/对象测试：`windowSizeFilterPriority`（但 `axElement` 为 `nil`，无真实 AX frame 竞争，缺乏对照组）；`excludesSelfProcessWindows`（测 `ManagedWindows`）。
  - **缺陷**：未测试 `makeWindow` 对 `kCGWindowBounds` 字典的解析；缺乏「CG bounds 判定不通过但 AX frame 合规」的对抗测试。
- **B 的测试（15 条）**：
  - **核心对照组测试**：`cgBoundsWins`（CG 1470x32, AX 800x600）与 `cgBoundsDecidesAgainstAX`（CG 1470x32, AX 1470x923），精准证明了 CG 细条能否定 AX 虚假尺寸。
  - **字典反序列化测试**：`makeWindowReadsBounds`、`makeWindowWithoutBounds`，直接给 `makeWindow` 喂 CGWindowList 字典。
  - **端到端过滤测试**：`wideFilterDropsStrip`、`filterDropsOwnProcess` 等。
- **结论**：**B 的测试强度在对照组有效性、字典解析覆盖和场景深度上全面优于 A**。

### 攻击点 6：哪版报告更诚实
- **版本 B**：诚实度极高。坦白承认「未做真机验证」，并在 §4 中公开说明「代理窗口自指排除是防御性加的，依据是诊断车道已经落库的既有结论，不是我在本车道新跑出来的观测」，清晰划定了推导与观测的界限。
- **版本 A**：在交付消息和报告 §4 中使用「核实结论：属实」这一断言。但通读 A 的报告，其证据主要来自引用诊断报告 §4 场景 3 的既有结论与代码分析。A 在修复后的场景 3 实测中并未提供 `OverflowProxyWindow` 实际被创建但被成功过滤的独立观测凭据，属于在已有结论基础上的**过度断言（Overclaim）**。
- **结论**：**B 在报告诚实度与推断边界的审慎把控上明显优于 A**。

### 攻击点 7：`isStandardWindow` fallback 两版都没改 —— 对吗？
- **引用核实**：B 引用了 `Sources/SpoolCore/Floating/WindowClassifier.swift:32`：
  > …what keeps an implementer from reaching for `Window.isStandardWindow` (whose size fallback misclassifies large subrole-less windows).
  经比对源码，B 的引用一字不差，上下文准确。
- **正确性分析**：
  无 AX 句柄的小窗口（如 32pt 细条），其 `frame` 为 `nil`，原 fallback `(frame?.width ?? 0) > 50` 已经返回 `false`。
  若在 D4 修复中轻率把 fallback 改为读 `cgBounds`，会导致大尺寸无 subrole 窗口（如屏幕取色板、大面积无 AX 辅助画板）被错误放行为 `isStandardWindow`，引发误平铺或误纳管。
- **结论**：**两版均保持 `isStandardWindow` 不动，判定完全正确**。

### 攻击点 8：越界与分层
- **A 的做法**：修改了 `SpoolCore/Floating/ManagedWindows.swift`，引入应用层字符串判断。
- **B 的做法**：仅在 `SpoolKit` 的 `WindowFilterOptions` 中增加 `excludesOwnProcessWindows: true`，`SpoolCore` 零改动。
- **结论**：B 的分层更加优雅纯粹。但任务书明确允许修改 `ManagedWindows.swift`（仅要求论证），且 A 的修改在功能上稳固成立。分层差异属于设计质量分歧，不构成弃用已测代码的重构理由。

---

## 4. 综合对比表与裁决建议

### 对比矩阵

| 评估维度 | A（已合并 `3356445`） | B（未合并 `70fae3c`） | 胜出方与简评 |
| :--- | :--- | :--- | :--- |
| **根因修复（D4）** | CG bounds 优先，未知尺寸拦截 | CG bounds 优先，未知尺寸拦截 | **平手**（逻辑完全一致） |
| **枚举入口完整性** | 覆盖全 3 个入口（分散调用） | 覆盖全 3 个入口（统一 chokepoint） | **B 微胜**（架构更优，但 A 无遗漏） |
| **自身进程排除** | `SpoolCore/ManagedWindows`（按 PID + 名字） | `SpoolKit/WindowFilterOptions`（按 PID） | **B 胜**（分层纯粹，无硬编码） |
| **单测强度与质量** | 4 条，无 CG vs AX 对抗对照，未测字典解析 | 15 条，严格对抗对照，测了字典解析与完整链路 | **B 大胜**（测试设计典范） |
| **真机验证凭据** | **完整实测**（三场景 `floating` 1/1/3 → 0/0/0） | **明确未做**（零真机凭据） | **A 大胜**（已在生产环境证伪与闭环） |
| **工程替换成本** | 当前已在 main，已有后续提交依赖 | 替换需 revert/覆盖，且需废弃真机数据重新实测 | **A 胜**（已落库沉没资产） |
| **报告诚信与自洽** | 自指措辞有过度断言，但真机前后数据自洽 | 推断与实测边界极其清晰，坦诚严谨 | **B 胜**（符合严谨工匠标准） |

### 裁决执行策略：保留 A + 回灌 B

```mermaid
flowchart LR
    subgraph CurrentMain["当前 main 分支 (3356445 / 1afbfe6)"]
        A_Core["版本 A 核心修复<br/>(保留已有真机验证基线)"]
    end

    subgraph BackportB["从版本 B (70fae3c) 回灌"]
        B_Tests["1. WindowSizeFilterTests (15条测试)<br/>- CG vs AX 优先级对抗对照<br/>- kCGWindowBounds 字典解析测试"]
        B_Choke["2. WindowEnumerator.filtered() 重构<br/>- 消除 3 处分散过滤代码"]
    end

    BackportB -->|增量 Cherry-pick / PR| CurrentMain
```

### 回灌清单（Backport Checklist）
1. **测试回灌（最高优先级）**：
   - 提取 B 的 `Tests/SpoolKitTests/WindowSizeFilterTests.swift` 整体引入。
   - 将 `WindowEnumerator.makeWindow` 和 `WindowEnumerator.filterSize` 的访问修饰符由 `private` 改为 `static internal`，以便单测驱动。
   - 移除 A 中缺乏对照意义的 `windowSizeFilterPriority` 单测，消除测试维护冗余。
2. **chokepoint 重构回灌（中优先级）**：
   - 在 `WindowEnumerator` 中引入 `filtered(_:filter:)`，将 `enumerateWindows`、`enumerateVisibleWindows`、`enumerateOnScreenWindows` 内部统一收敛，消除重复过滤逻辑。
3. **分层清理（低优先级，可在后续架构重构中实施）**：
   - 将自身进程排除由 `ManagedWindows` 下沉至 `WindowFilterOptions(excludesOwnProcessWindows: true)`，剥离 `ManagedWindows` 中对 `SpoolApp`/`spool` 的字符串检查。

---

## 5. 编译与测试日志尾部（真实执行输出）

### 版本 A（worktree: `fix-d4-a`）
- **`swift build`**：
  ```
  Building for debugging...
  Build complete! (0.20 sec)
  ```
- **`swift test`**：
  ```
  ✔ Test "passesMinimumSize returns false when candidate size is unknown (nil)" passed after 0.031 seconds.
  ✔ Test "window passesMinimumSize prioritizes cgBounds over AX frame and handles nil" passed after 0.031 seconds.
  ✔ Test "passesMinimumSize returns false when size is below minimum dimensions" passed after 0.031 seconds.
  ✔ Test "ManagedWindows excludes windows belonging to Spool's own process" passed after 0.024 seconds.
  ✔ Suite "Window filter presets" passed after 0.189 seconds.
  ✔ Test "an infinite loop is aborted by the wall-clock budget" passed after 0.216 seconds.
  ✔ Suite "Lua runtime" passed after 0.218 seconds.
  ✔ Test run with 241 tests in 19 suites passed after 0.219 seconds.
  ```

### 版本 B（worktree: `fix-d4-b`）
- **`swift build`**：
  ```
  Building for debugging...
  Build complete! (0.21 sec)
  ```
- **`swift test`**：
  ```
  ✔ Suite "Window size floor reads CG bounds (D4)" passed after 0.038 seconds.
  ✔ Test "Window enumerator queries unified Window list" passed after 0.180 seconds.
  ✔ Test "SpoolKit top-level facade with unified Window" passed after 0.180 seconds.
  ✔ Suite "SpoolKit Unified Window Model Tests" passed after 0.181 seconds.
  ✔ Test "the wider enumeration still applies the size floor" passed after 0.182 seconds.
  ✔ Test "the wider enumeration never returns a window the narrow one lacks" passed after 0.188 seconds.
  ✔ Suite "Window filter presets" passed after 0.188 seconds.
  ✔ Test "an infinite loop is aborted by the wall-clock budget" passed after 0.223 seconds.
  ✔ Suite "Lua runtime" passed after 0.226 seconds.
  ✔ Test run with 252 tests in 20 suites passed after 0.227 seconds.
  ```

---

## 6. 三个工作区 Git 状态验证

```sh
$ git -C /Users/W/Workspace/Personal/spool status --porcelain
# (输出为空，干净)

$ git -C /Users/W/.orca/workspaces/spool/fix-d4-a status --porcelain
# (输出为空，干净)

$ git -C /Users/W/.orca/workspaces/spool/fix-d4-b status --porcelain
# (输出为空，干净)
```

三处仓库/worktree 均未产生任何文件修改、临时文件遗留或未跟踪文件。

---

## 7. 不确定的地方

1. **同伴进程（SpoolApp 与 spool CLI）的真实窗口行为**：
   A 增加 `appName == "SpoolApp" || appName == "spool"` 的初衷是为了防止独立的菜单栏 Companion（`SpoolApp`）窗口被 CLI 守护进程（`spool`）误纳管。在当前工作区环境下未对 `SpoolApp` 启动真实 GUI 菜单栏窗口进行实测，因此无法彻底确认在 GUI + CLI 双进程运行态下，仅按 PID 排除（版本 B 的方案）是否足够覆盖 Companion 窗口。
2. **真机对 `OverflowProxyWindow` 的触发概率**：
   由于真机实测未复现出离屏溢出窗口的代理纳管现场，代理窗口自指问题在极端窗口数量/超小分屏容器下是否会产生次生抖动，仍属于理论推导和诊断结论，有待长期运行观测。
