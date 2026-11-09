# Spool 项目交接文档

**交接时间**：2026-11-07（首版） / 2026-11-08（第一任协调者） / 2026-11-10（第二任协调者）
**main HEAD**：`8c8160c`
**测试**：295 passed / 22 suites
**构建**：干净，工作区 clean，**没有残留 branch 或 worktree**

> **给接手者的第一句话**：能在这台机器上做的工作**已经全部做完并合并**。
> 剩下的三项（队列 6、7、9）都需要**第二块物理显示器**才能验证，在单屏上写只能靠猜，所以没做。
> 下一步是**真机全功能验证**（第 6 节那份清单），那是操作者明确要求「全部功能完成后一次性做」的事。
>
> 不要自己 review 代码，不要跳过独立审核直接合并，所有改动都走 A/B。

---

## 1. 项目是什么

> **⚠️ README 有一半是 Rust 时代的文档。**
> `README.md` 里 `About` / `Why Spool?` / `Configuration` / `Dispatching Actions` /
> `Running Client Scripts` / `Running as a service` 这几节描述的是**已归档的 Rust 实现**，
> 里面的 `spool window ...`、`spool space ...`、`spool script ...`、`spool.bind(...)`、
> `spool.setup{...}` 在 Swift 版本里**都不存在**。
> 我已在 README 顶部和 `### Configuration` 前各加了一条警告，但没有重写那几节
> （重写等于凭猜测描述 Swift 版应有的行为，不如明确标注「这是旧实现」）。
> **Swift 版本的真实命令清单以 `spool --help` 的输出为准**，它是对的。


Spool 是一个 macOS 平铺窗口管理器，正在从早期的 Rust（PaperWM 风格横向条带）重构为 **Swift 6 + i3wm 容器树风格**。旧 Rust 代码完整归档在 `archive/`（**只读，不要改**）。

技术栈：

```text
Package.swift
Sources/
  SpoolKit/     macOS 基础设施（窗口枚举、AX/SkyLight 桥接、几何模型、IPC 客户端）
  SpoolCore/    核心引擎（容器树、四态布局、浮层、浮动层、焦点、同步、IPC 服务端）
  spool/        守护进程 + CLI
  SpoolApp/     菜单栏 app
Tests/SpoolKitTests/   108 个测试
```

规模：59 个 Swift 文件，源码 7699 行，测试 2093 行。

**必读文档**（`AGENTS.md` 里有完整索引）：

| 文档 | 内容 |
| :--- | :--- |
| `docs/DESIGN_SPEC.md` | 核心蓝图：容器树、四态渲染、气泡底板、分割把手、配置项 |
| `docs/I3_FOCUS_DIRECTION_LOGIC.md` | i3 方向聚焦算法逐行拆解；§9 记录 Spool 现状 |
| `docs/I3_FLOATING_WINDOWS.md` | i3 浮动窗口机制；§9 是 Spool 的定稿规格 |
| `docs/WINDOW_CONSTRAINTS.md` | SkyLight 零闪烁尺寸约束探测 |
| `docs/BACKLOG.md` | 已确认未开工的需求（跨屏 / 跨 Space） |
| `AGENTS.md` **§1.1** | **写重构任务书的规矩：判据必须可追溯** |

---

## 2. 我的角色与工作方式（重要，请沿用）

我是**协调者 / 项目经理**，不是实现者。

### 分工铁律（三角分离，不要自己 review 代码）

| 角色 | 谁 | 做什么 |
| :--- | :--- | :--- |
| **协调者** | 我（现交接给你） | 拆任务、写任务书、派发、跑 build/test、看 diff 越界、按判据裁决、合并 |
| **实现** | agy（antigravity）/ pi | 读规格、写代码、写测试、提交、写报告 |
| **审核** | **另一个独立 agent** | 读代码找缺陷、判断合并是否安全 |

### 核心规则：协调者不要自己 review 代码

**协调者只做机械验证**：`swift build`、`swift test`、`git diff --stat` 看有没有越界改文件、`git log` 确认提交存在。

**代码层面的 review 必须开一个专用 agent 做**，理由有三条：

1. **协调者已经看过任务书和自己的裁决，会带着确认偏误读代码。** 我这几轮确实漏过问题 —— 比如 `checkAndUpdateFocus` 里那段浮动分支是死代码，我自己写完之后还给它加了 `Spec: §9.7.3` 的注释，看起来很有条理，实际永远执行不到。是独立审核者用变异测试找出来的。
2. **A/B 两条车道由同一个协调者裁决时，容易变成「谁的风格我熟就选谁」。** 开独立审核 agent 审两份，它能给出我没想到的角度。
3. **合并前的最后一道检查不能和写任务书的是同一个人。**

### 审核 agent 该怎么开

**不要用「临时工作代理」那种会自己关闭会话的形态。** 审核发现问题时**必须能把问题发回给它重审**，会话一关就做不到这一点。

具体要求：

1. **用 `orchestration worker-start` 派到 worktree，不要用会自关的一次性代理。**
2. **派的时候加 `--keep-open`**，否则它交付后会自动关闭（worker 状态变 `released`，之后无法续聊）。
3. 如果它已经关闭了，用 `orca orchestration worker-keep-open --dispatch <id>` 重新打开，**不要重新派一个新的**（历史会丢）。
4. 每次审核都是「派 → 等 → 协调者判断是否合格 → 不合格就打回让它重审」的循环，直到没有真问题为止。

```bash
# 建只读审核 worktree
orca worktree create --name review-xxx --no-parent --setup skip --json
cd /Users/W/.orca/workspaces/spool/review-xxx && git reset --hard <target-sha>

# 派审核者：必须 --keep-open，否则交付后自关，问题就打不回去了
orca orchestration worker-start \
  --spec-file /tmp/task-review-xxx.md \
  --worktree path:/Users/W/.orca/workspaces/spool/review-xxx \
  --agent pi \
  --keep-open \
  --task-title "Review xxx" --json

# 发现问题打回重审（不重新派，历史保留）
orca orchestration send --to dispatch:<id> \
  --subject "Round 2: these findings are wrong or incomplete" \
  --body "<逐条说明哪里错了、要它重审什么>" --json
```

**实现车道也一样要 `--keep-open`。** 本项目的真实教训：`setOrientation` 那条车道交付后自动关闭，当我想让它补一条改进（落选方案里的优点）时，只能重开或重派 —— 而重派就丢了任务书上下文。

审核任务书必须写明：

- **只读，不改文件，不提交**（写进第一段）
- 要审的 commit 范围和基线 SHA
- 实现者的报告路径（`/tmp/report-xxx.md`），并说明**报告可能不准确，必须自己验证**
- 具体要攻击的点（不要泛泛地「看一下」）
- 报告写到 `/tmp/review-xxx.md`，给协调者发一句摘要 + 路径

**审核 A/B 两份时要额外要求它做「交叉比对」**：

- 逐维度列出两份的做法差异
- 判断哪份更好，并给出**可追溯的依据**（不是「我觉得」）
- **落选那份里做对了什么，胜出那份缺了什么** —— 这是回灌清单的来源（见下一节）

审核 agent 划得来，因为**它挖出来的问题都是真问题**。本项目的例子：

| 审核是用什么方法挖出问题的 | 挖出了什么 |
| :--- | :--- |
| **变异测试**（删掉实现代码，重跑测试看是否变红） | 有 3 个测试是「空转」的 —— 删掉被测代码它们依然绿 |
| **真实窗口实测** | 实现者说「同 App 场景不会发生」，实测 10/10 复现 |
| **逐条核对行号** | 报告里 9 处文件:行引用是错的 |
| **读报告里的「已修复」声明并去代码找证据** | 一处「天然成立」的说法是错的，实际需要显式代码 |

**审核 agent 也可能失败**（pi 遇到 503 会中断）。中断就 `orca orchestration send --to dispatch:<id>` 续跑，不要重新派。

### 裁决之后的规则：落选方案里的优点要回灌给胜出方

A/B 不是「选一个、丢掉另一个」。**赢的那份也需要吸收输的那份里做对的地方。**

流程：

1. 出 **A/B 对比表**（我这两轮用的格式：逐维度列出两边的做法 + 谁更好 + 依据）
2. **选出胜者**
3. **写一份「落选方案的优点清单」**，逐条说明：
   - 落选方做对了什么（贴代码或测试断言）
   - 胜出方缺这一点会造成什么后果（具体到「哪个场景会错」）
   - 建议怎么补进胜出方
4. **把清单派回给胜出方的 agent**（它还在线的原会话，用 `orca orchestration send`），让它改完再提交
5. 改完后再走一次审核

**为什么要有这一步**：胜负通常是「关键行为」上的胜负，不是全盘碾压。本项目的实例：

| 轮次 | 胜者 | 落选方的优点 | 后果 |
| :--- | :--- | :--- | :--- |
| `swapDirection` | pi（处理了 focus 在 split 上） | agy 的版本更短、guard 更早 | 无实质损失，可不回灌 |
| `SpaceID` | agy（`RawRepresentable` 自动 Codable） | pi 主动发现 `isWindow` 零调用点并写进报告 | **应该回灌**：胜者报告里没提这个发现 |
| `setOrientation` | 待审 | agy 用了 `Set<UUID>` 收集链，pi 用 while + `findNode` | agy 更直观但要多一次 `findParent` |

**回灌的对象是「胜出方的会话」，不是新开一个。** 原会话有任务书和实现细节的完整上下文，重开等于让它重新读一遍。

**所以派活时必须加 `--keep-open`。** 不加的话 worker 交付后自动 `released`，会话关闭，既打不回改进也打不回问题。

如果已经关闭了：先试 `orca orchestration worker-keep-open --dispatch <id>` 重开。真的开不回来，才重新派一个带「只做这一条改进」的小任务书 —— 那会丢掉原来的任务书上下文，能避免就避免。

### 协调者可以自己做的事

- 派活、写任务书
- 跑 `swift build` / `swift test`
- `git diff --stat` / `git diff --name-only` 检查越界
- `git cherry-pick` 合并
- 读实现报告和审核报告，做 A/B 裁决
- 改文档（`docs/`、`AGENTS.md`）

### 协调者不要做的事

- 写业务代码（除非是紧急修复且已告知操作者）
- **自己 review 代码并代替审核 agent**
- 自己裁决自己写的实现

### A/B 并行铁律（操作者明确要求）

**所有改动都派给两个 agent，在两个 worktree 里做同一份任务，然后我对比裁决。**

- 两边任务书**内容完全相同**，只有报告路径不同
- 两边**互相不知道对方存在**（避免趋同）
- 粒度要细：一个任务只做一件事，积少成多
- 能并行的并行，但**文件有重叠的不能并行**

### 裁决标准（事先固定，避免事后挑对自己有利的）

- **重构类**：用 `AGENTS.md §1.1` 的判据（Fowler 的 Extract Class 机制 / Feature Envy / Divergent Change；Martin 的 SRP）。**禁止用行数或依赖数当硬指标** —— Chidamber & Kemerer 的 Ce 指标没有经典阈值。
- **功能类**：测试是否覆盖关键边界、是否守住了不该退化的场景
- **我自己跑** `swift build` + `swift test`，不采信报告里的自述

### 派活命令模板

```bash
# 建 worktree
orca worktree create --name <name> --no-parent --setup skip --json
cd /Users/W/.orca/workspaces/spool/<name> && git reset --hard <base-sha>

# 派 agy（必须带 high effort；--keep-open 让交付后会话仍在，能打回重改）
orca orchestration worker-start \
  --spec-file /tmp/task-xxx-a.md \
  --worktree path:/Users/W/.orca/workspaces/spool/<name> \
  --agent antigravity --model gemini-3.8-flash --effort high \
  --keep-open \
  --task-title "<title> - <lane>" --json

# 派 pi（不能带 --model/--effort，它拒绝；思考等级来自 PI_REASONING_LEVEL=high 环境变量）
orca orchestration worker-start \
  --spec-file /tmp/task-xxx-b.md \
  --worktree path:/Users/W/.orca/workspaces/spool/<name> \
  --agent pi \
  --keep-open \
  --task-title "<title> - <lane>" --json

# 合并胜者
git cherry-pick <sha>
# 清理
orca worktree rm --worktree name:<name> --force --json
git branch -D wxxxcxx/<name>
```

**已踩过的坑**：

- `--agent claude` 是 `agent_unconfigured`（未启用）
- `--agent pi --model ...` 被拒："Agent pi does not support launch-time model selection"
- pi 遇到 503 之类的 provider 错误会中断，**用 `orca orchestration send --to dispatch:<id>` 让它续跑**，不要重新派（历史会丢）
- 消息里带反引号会被 bash 当命令替换，**用 python 写文件再 `cat` 传入**
- **不加 `--keep-open` 的 worker 交付后自动 `released`，会话关闭。** 此时既不能打回重改，也不能回灌落选方案的优点。`--keep-open` 是默认必加的。已关闭的用 `worker-keep-open --dispatch <id>` 重开，不要重派

### 任务书必写的六项

1. 背景（为什么做这个）
2. 精确的行为要求（含边界）
3. 禁止清单（不许动哪些文件）
4. 必须新增的测试（逐条列出断言）
5. 报告要求（写到 `/tmp/report-xxx-<lane>.md`，贴 build/test 原始输出尾部、commit SHA）
6. **每条约束标注出处**（AGENTS.md §1.1 的要求）

---

## 3. 已完成的工作（按时间顺序）

### 3.1 方向聚焦改成 i3 树遍历

旧的几何中心算法（半平面 5px 容差 + `abs(dx)+abs(dy)*2` 加权距离）已**整段删除**，改为 i3 的 `get_tree_next` 语义：

- 向上冒泡 + 兄弟链表首尾回环
- 四档 `focus_wrapping`（`off` / `on` / `force` / `workspace`）
- 每容器 `focusStack` 焦点栈
- 命中后 `descendFocused` 下沉到叶子

文档：`docs/I3_FOCUS_DIRECTION_LOGIC.md` §9。

### 3.2 浮动窗口层

规格在 `docs/I3_FLOATING_WINDOWS.md` §9。核心结构：

```text
ContainerTree（零改动，纯平铺）
  + FloatingLayer（扁平 [WindowID] 列表，不进树，无 parent/child）
  + FocusOwner（单一真相源的枚举：.tiling(UUID) | .floating(WindowID) | .none）
```

关键实现：

| 文件 | 职责 |
| :--- | :--- |
| `Sources/SpoolCore/Floating/WindowClassifier.swift` | 两级分类（本地判定 + AX 探测），`subrole == nil` 永不判 tiled |
| `Sources/SpoolCore/Floating/FloatingLayer.swift` | 双序（`order` 栈序 + `recency` MRU）+ 分类缓存 |
| `Sources/SpoolCore/Floating/ManagedWindows.swift` | 三个分类缓存、代理窗口池、截图注册 |
| `Sources/SpoolCore/Floating/FloatingGeometry.swift` | move/resize 纯算术 + 三层判定（applied / clamped / refused） |
| `Sources/SpoolCore/Floating/FloatingGeometryCommands.swift` | settle 标志 + 几何命令 |

**实测过的关键事实**（不要再怀疑，也不要重复测）：

- `AXUIElementSetAttributeValue` 会返回 `rc=0` 而窗口完全没变（Finder 桌面窗口：1470×956 请求改 1410×896，1 秒 20 次轮询一次没变）
- 静默夹取：DBX 请求 `(800,2000)` 得 `(900,922)`；请求 `(5000,5000)` 得 `(5000,922)`，`rc` 都是 0
- 生效延迟 **50–55ms**，必须轮询不能立刻读
- `AXRaise` 能重排**后台 App 之间**的窗口层级（实测 index 7→6、5→1），但**越不过前台 App**（停在 index 1）
- `SLSOrderWindow` 对第三方窗口一律 `rc=1000`，**不要用它**
- **同 App 情形下**，聚焦平铺窗口会让浮动窗口掉到下面（10/10 复现），5 种 AX 操作顺序都无法同时满足「浮动在上 + 焦点在平铺」→ 已登记为已知缺口

### 3.3 其他修复

| 修复 | 说明 |
| :--- | :--- |
| 固定尺寸窗口永远卡在代理 | `minW == maxW` 时容器 732 以上就进 State2（之前只有精确 740 才行）。改的是 `TilingEvaluator.swift` |
| JSON 配置 + `focusWrapping` 默认 off | `~/.config/spool/config.json`，部分字段解码、未知字段忽略、非法值报错回退整份默认 |
| `SpaceID` 强类型 | `RawRepresentable` + `UInt64`，编码成裸数字 |
| `swapDirection(_:)` | 按方向交换窗口，复用 `getTreeNext` + `descendFocused` + `swapNodes` |
| `setOrientation(_:)` | 翻转从「焦点最近祖先 split」到根的整条链（AeroSpace 语义） |

### 3.4 Lua 配置改造（L1–L6，2026-11-09/10）

配置从 `~/.config/spool/config.json`（JSON）改成 `~/.config/spool/init.lua`（Lua 脚本）。
完整设计见 **`docs/LUA_CONFIG_DESIGN.md`**。

| 步 | 内容 | commit |
| :--- | :--- | :--- |
| L1 | vendoring Lua 5.4.7（32 个 `.c` + 22 个内部头）到 `Sources/CLua/`；`LuaRuntime` 包装层，含 instruction hook + 墙钟双预算 | `7cfa37e` |
| L2 | `KeyChord` 解析（`"cmd+alt+h"` → 修饰键 + 虚拟键码），`Carbon.HIToolbox.Events` 窄导入 | `72e895c` + `ce52ace` |
| L3+L4 | `Sources/SpoolKit/Resources/default.lua` 资源包 + 启动复制 + `LayoutConfig` 切 Lua | `f64adc9` + `c88a892` |
| L5 | `spool config path/check/reset/show` 四子命令 | `c89c38e` + `a77c4e3` |
| L6a | 删 `mapKeyCodeToAction`；`KeyBindingTable` 按配置查表（`Sendable` 不可变快照，O(1)） | `9ca39d7` |
| L6b | `AppDelegate` 把 `config.keyBindings` 传给 manager | `5b8aa79` + `be592ca` |

**几条关键设计决定**（都有出处）：

- **沙箱**：配置求值时清掉 `coroutine` / `pcall` / `xpcall` / `error`。理由：预算中止抛的是普通 Lua error，
  `while true do pcall(function() while true do end end) end` 会永不返回（L1 实测 >320 秒）。
  清掉之后同样代码 **0.95 毫秒**中止。实测证明纯 Lua 无法重新装回真正的错误捕获
  （那需要 C 层的 `setjmp`/`longjmp`），所以这是结构性防护而不是表面防护。
- **`LayoutConfig.default.keyBindings` 是空列表**，12 条默认只在 `Resources/default.lua` 一处。
  理由：用户写 `keys = {}` 或配置语法错误时，不该被默认值意外恢复快捷键（fail-safe），
  且避免「Swift 硬编码 + lua 文件」双源漂移。
- **`GlobalHotkeyManager` 的绑定表是不可变 `Sendable` 快照**，C 事件回调读快照而不是读主 actor 状态。
  理由：之前的 `nonisolated(unsafe) static var activeBindings` 在 tap 线程遍历、主线程重写，是真实数据竞争。

### 3.5 拆分 `TilingCoordinator`（1310 → 394 行）

拆成 12 个类型，**全部 0 个注入闭包**（构造时传对象引用，不是传闭包）：

```text
TilingCoordinator   394  只做接线和排序
FocusController     397  焦点 owner、命令、气泡、OS 焦点
ManagedWindows      309  缓存 + 代理池 + 截图注册
WindowModel         245  Space、树、成员、协调、层切换
FloatingGeometryCommands 137
FocusBackdrop       114
SplitHandles        107
LayoutApplier       100  无状态
SystemEventSources   80
DragToSwap           69
SpaceTrees           65
SafetyRestorer       61
ScreenBounds         32  无状态
```

**已知遗留**（上一轮的 lane B 自己承认的）：

- `WindowModel`（245 行）和 `FocusController`（397 行）仍是两个大类型，按 Fowler 的 Divergent Change 可能还能再拆
- `LayoutApplier` 是无状态命名空间，只能从调用点发现
- 拆分时的五条边界条件是从控制流论证的，**没有测试**

---

## 4. 第一批 A/B 产出（**已全部裁决并合并，本节仅存档**）

**基线全部是 `dd2b983`。四条车道都已处理完毕：两份合并、两份落选。详见第 9 节。**

| 车道 | 任务 | agent | dispatch | 状态 |
| :--- | :--- | :--- | :--- | :--- |
| `redraw-a` | 切 Space 跳过无变化的代理窗口 | agy high | `ctx_ac575aa0071e` | ✅ `2b6494c`，117 tests |
| `redraw-b` | 同上 | pi | `ctx_0bf948b45bd5` | ✅ `d02322f`，129 tests |
| `flip-orient` | `setOrientation` 树操作 | agy high | `ctx_2d9e135ef9d7` | ✅ `3a0fefb`，115 tests |
| `flip-orient-b` | 同上 | pi | `ctx_a61a631ec6d9` | ✅ `effef4e`，115 tests |

**四份产出全部未合并。**

**任务书**：

- `/tmp/task-space-redraw-a.md` / `-b.md`
- `/tmp/task-flip-orient-a.md` / `-b.md`

### 4.1 「切 Space 时代理窗口重绘」的根因（已定位）

`TilingCoordinator.handleSpaceChanged()` 里：

```swift
model.adoptSpace(newSpaceID, config: config)
applyLayout()        // ← 完整布局
syncWindows()        // ← 内部若 membershipChanged 再调一次
```

`LayoutApplier.apply` 对**每个** `tree.allLeaves()` 无条件调 `apply(state:to:)`，代理分支无条件做四件事：

1. `proxy.update(state:config:)` — 内部无条件 `setFrame` + 重排 3 个 subview
2. `proxy.orderFront(nil)`
3. `window.setFrame(offscreenRect)` — 把真实窗口移到离屏
4. `managed.registerSnapshot(...)`

**没有任何「状态没变就跳过」的判断。**

任务书要求修的三个关键点：

- **什么算相等**：按 state 类型比较影响副作用的字段（`.normal` 比 frame；`.blurSnapshotProxy` 比 proxyRect/offscreenRect/ratio/captureSize 四项）
- **真实窗口可能被外力移动**：跳过条件必须加「真实窗口当前 frame == 上次的 offscreenRect」，否则窗口被拖走后永远拉不回来
- **不许为了可测性过度抽象**（不要为此搞出协议层）

### 4.2 `setOrientation` 的一个真实命名问题（未解决）

`setOrientation(.horizontal)` 听起来像「把目标设成 horizontal」，但实际会**翻转整条祖先链**，可能导致祖先的朝向变得**不是**参数指定的值。

举例：`hsplit[A, vsplit[B, C]]` 焦点 B，`setOrientation(.horizontal)`：
- 目标是 vsplit（vertical）→ 变 horizontal
- **根 hsplit → 变 vertical** ← 不是参数说的 horizontal

`flip-orient-b` 在报告里也指出了这个（`Bool` 返回值无法区分「已经是目标朝向」和「没有可翻转的东西」）。

**这是下一个接手者要考虑的：API 名字是否该改成 `flipOrientationChain()` 或返回更丰富的类型。**

### 4.3 一个我已经答过的测试设计问题

`flip-orient` 车道问：测试 7（焦点在 split 上）该用 `.horizontal` 还是 `.vertical`？

**答案：`.vertical`。** 理由：

- 目标 = 焦点 split 的**最近祖先 split** = 根 hsplit
- 根 hsplit 已经是 horizontal，用 `.horizontal` 会命中 noop，测试就白写了
- 用 `.vertical` → 根翻成 vertical，**内部那个 vsplit 不动**（链是从 target 往上，不是从 focused 往上）

预期结果：`vsplit[ A, vsplit[B, C] ]`，`focusedNodeID` 仍是内部 vsplit。

**这个「链的起点是 target 不是 focused」是容易搞错的点，要写进实现注释。**

---

## 5. 待办队列（协调者 2026-11-08 更新）

**main HEAD = `8c8160c`，`swift test` 295 tests / 22 suites 全通过，工作区 clean。**
所有车道 worktree 与分支都已清理，`git worktree list` 只剩 main。

| 序 | 任务 | 依赖 | 状态 |
| :--- | :--- | :--- | :--- |
| 1 | `setOrientation` 树操作 A/B | — | ✅ 已合并 `917e3b7` + `4030e8c` |
| 2 | 切 Space 跳过无变化重绘 A/B | — | ✅ 已合并 `c93006e` + `ea9d17a` |
| 3 | `swap` 的 RPC + CLI 接线 | — | ✅ 已合并 `5347448` + `9e3e3cb` |
| 4 | `layout` 的 RPC + CLI 接线 | — | ✅ 已合并 `7a81150` + `929efe2` + `c8a57cf` |
| 5 | `Display` / `DisplayID` 类型 | — | ✅ 已合并 `ba54bc6` + `c4c62c7` |
| 6 | `SpaceTrees` 按 Display 分组 | 步 5 | 🔴 **卡在多屏硬件**：需要知道多屏时顶层数组排序、副屏默认 Space 的 uuid |
| 7 | `adoptSpace` 播种逻辑修复 | 步 6 | 🔴 同上 |
| 8 | `FocusController` 再拆（可选） | — | 可选重构，不阻塞功能 |
| 9 | 跨屏 / 跨 Space 移动窗口 | 步 6、7 | 🔴 同上 |

**为什么 6、7、9 没做**：诊断（`/tmp/report-diagnose-d4.md` 与 `/tmp/report-display-probe.md`）
明确列了四项多屏行为**本机无法验证**：多屏时顶层 `CFArray` 的排序规则、副屏默认 Space 的 `uuid`
是否也为空字符串、多屏时 `SLSGetActiveSpace` 返回哪块屏的 Space、屏幕拔插时的 Space 迁移/collapse 行为。
在单屏上实现这三项只能靠猜，猜出来的代码不如不写。

### 真机测试发现的缺陷（2026-11-08，优先级最高，先修这批）

真机自动化测试在 main `2758f17` 上跑了 15 条用例，**PASS 13 / FAIL 2**，挖出 4 个真实缺陷。
完整报告含复现步骤、数值证据与探测工具源码：**`/tmp/report-realcheck.md`**。

| 编号 | 严重度 | 缺陷 | 可疑位置 | 复现率 |
| :--- | :--- | :--- | :--- | :--- |
| **D1** | **阻塞** | `spool quit` 里 `Task { coordinator?.stop() }` 与紧随其后的 `exit(0)` 竞争，异步 Task 来不及执行，`gracefulRestore()` 没跑 → 离屏停靠的真实窗口永久留在屏幕外。**修的时候又挖出第二个根因**：`setupSignalHandlers()` 把两个 `DispatchSourceSignal` 存在局部 `let` 里，方法返回即被 ARC 释放，而信号已先被设为 `SIG_IGN`，于是 Ctrl+C 和 `kill` 连 `stop()` 都进不去、进程根本不退出 | `Sources/spool/Server.swift` | 10/10 |
| **D2** | **高** | `retile()` 未排除浮动层窗口，把浮动窗口重新塞回平铺树 → `managedWindows` 虚增（2 个窗口报 3），浮动失效 | `Sources/SpoolCore/Runtime/WindowModel.swift` | 10/10 |
| **D3** | 中 | CLI 没有 `spool toggleFloating` 子命令（RPC 与菜单栏都有） | `Sources/spool/main.swift` 的 `switch command` | ✅ **已修** `9844a5a` + `1edad16` |
| **D4** | 中 | 全屏 Space 冷启动时把一个 32pt 高的非标准窗口纳管成浮动窗口（`managedWindows=1`，期望 0） | `Sources/SpoolCore/Floating/WindowClassifier.swift` + `Window.swift:101-107` 的 `isStandardWindow` fallback | 10/10 |

**D1 与 D2 已修完并合并**（`9eed7a1`、`e4c61a7`，193 tests）。
修复 D1 时发现「SIGINT/SIGTERM 信号源被释放」是独立的第二个根因，两条都记在 `9eed7a1` 的 commit body 里。

两个已确认的测试缺口（都是架构边界，不是疏忽）：
- `retile()` 的调用本身无单元测试守护（变异把修复移除后 193 条测试全绿），因为 `WindowModel` 硬编码调
  `SpoolKit.visibleWindows()`，没有可注入抽象。只能靠真机验证。
- `SpoolServer.stop()` 同理（`spool` 目标不被 `SpoolKitTests` 依赖）。

**D3、D4 均已修完并合并。**

D4 的诊断结论（`/tmp/report-diagnose-d4.md`）纠正了一个传播过的错误判断：
**Orca 主窗口 `wid=22654`（1470×923）分类是正确的**（`AXStandardWindow` + 全屏 → `.ignored`）。
真正被误纳管的是 **Orca 的 32pt 工具条 `wid=22776`** —— 之前几份报告把它当成了主窗口。

D4 的真实根因：`WindowEnumerator` 的尺寸过滤写成
`if let minSize = ..., let frame = window.frame`。`window.frame` 走 AX 链，
无 AX 句柄的窗口（应用工具条、System Settings 内部 33pt 条、Spool 自己的代理窗口）
`frame` 返回 `nil`，`if let` 解包失败，**整个尺寸检查被静默跳过**，窗口直接放行，
随后在 `WindowClassifier.resolve`（`subrole == nil` → 兜底 `.floating`）被算作浮动窗口。

修复（`3356445`）：`makeWindow` 读取 `kCGWindowBounds`（`CGWindowListCopyWindowInfo` 本来就返回它，
不需要 AX 往返），尺寸过滤优先用它、AX frame 兜底、两者都拿不到时按「不可测即不纳管」处理；
同时按 PID 排除 Spool 自身进程的窗口（代理窗口确实会被自己的枚举纳管，已确证）。

三个真机场景实测：`floatingWindows` 从 1/1/3 全部降为 **0**，`tiled` 计数准确。

**回灌（`e0e4628`）**：A 合并后独立审核裁决「保留 A、但回灌落选方案 B 的三点」——
B 的 15 条测试能抓「cgBounds/AX 优先级反转」而 A 的抓不到（我把 A 的优先级反转后
8 条测试全绿，同样反转对 B 变红 2 条），另加 `filtered(_:filter:)` chokepoint 与
own-process 排除下沉到枚举层（并删掉 A 里 `appName == "SpoolApp"` 那类不可靠的字符串判断）。

### 一条口径更正（留给后来者，避免重复犯错）

修 D1 的 A 车道在报告里写「Task 来不及被**协作线程池**调度」。这个说法不对：
`Task { @MainActor in ... }` 投的是**主 actor 执行器**（Darwin 上是主线程的 `DispatchQueue.main` / `RunLoop.main`），
不是 Swift 的全局协作线程池。准确机制是 `exit(0)` 直接 `_exit` 终止进程、**不回到 RunLoop**，
所以主 actor 队列里那个还没开始的 Job 从未被泵取。

差别很重要：说「协作线程池」会让人以为任务跑在别的线程、只是来不及；说「主 actor 队列没被 drain」
才指向真实原因 —— 主线程忙着自己走完 `stop()` 并退出，根本没机会回到事件循环。

`D4` 的判断需要先核实一件事：那个 32pt 窗口的 AX subrole 到底是什么。我查过
`Sources/SpoolCore/Floating/WindowClassifier.swift:105-125`，它按规范实现了「subrole 为空一律浮动」，
这正是 `docs/I3_FLOATING_WINDOWS.md` §9.2 细则第 1 条要求的。所以要么是规范本身漏了这一类窗口，
要么是 `Window.isStandardWindow` 的 fallback 在某个更早的入口把窗口放进来了。**修之前先确认是哪一条。**

### Lua 配置改造（操作者 2026-11-08 追加，优先级高于上面第 6–9 项）

完整设计见 **`docs/LUA_CONFIG_DESIGN.md`**。操作者已确认四点：
配置路径 `~/.config/spool/init.lua`；`spool config reset` 覆盖前备份；
默认配置里写出当前 12 个键位（用户直接改，不是空表）；求值超时/死循环直接中止并整份回退默认。

| 序 | 任务 | 依赖 | 状态 |
| :--- | :--- | :--- | :--- |
| L1 | vendoring Lua 5.4.7 + `LuaRuntime`（含超时与 instruction hook） | — | ✅ 已合并 `7cfa37e`（pi 版，214 tests）|
| L2 | `KeyChord` 解析（`"cmd+alt+h"` → 修饰键 + 虚拟键码） | — | ✅ 已合并 `72e895c` + `ce52ace` |
| L3+L4 | `default.lua` + 资源打包 + 启动复制 + `LayoutConfig` 切 Lua | L1 | ✅ 已合并 `f64adc9` + `c88a892`（237 tests） |
| L5 | `spool config` 四个子命令（path/check/reset/show） | L3、L4 | ✅ 已合并 `c89c38e` + `a77c4e3` |
| L6a | 删 `mapKeyCodeToAction`，`KeyBindingTable` 按配置查表 | L2、L4 | ✅ 已合并 `9ca39d7` |
| L6b | `AppDelegate` 把 `config.keyBindings` 传给 manager | L6a | ✅ 已合并 `5b8aa79` + `be592ca`（295 tests）|

### 已知未接线（等待 Lua 配置改造完成）

- `swap` 与 `layout` 只有 CLI 入口，`SpoolApp` 的菜单项与 `GlobalHotkeyManager.Action` 里都没有。
  它们会随 L6（快捷键接线）一起补上，不需要单独立项。
- 浮动窗口持焦点时调用 `layout` 会翻转「上一次平铺焦点」的祖先链（`FocusController.swift:16` 说明该行为），
  语义待定，登记在 `docs/BACKLOG.md`。

### 两组 A/B 的裁决结果（有据可查）

| 任务 | 胜出 | 落选 | 判据 |
| :--- | :--- | :--- | :--- |
| `setOrientation` | pi `effef4e` | agy `3a0fefb` | 测试 7 写成两段式（先验 noop 再验翻转）；变异 M1 下 B 的测试 7 变红、A 的仍绿，A 无法防御 noop 被破坏 |
| `DisplayID` + `SpaceType` | pi `c593255` | agy `eede140` | A 的桥接测试用 `guard ... else { return }` 静默跳过（桥接返回 nil 时测试假阳性通过），B 用 `try #require` 且多一条 `CGDisplayGetDisplayIDFromUUID` 反向闭环测试；A 多余 import `ApplicationServices`。**协调者驳回了审核「把新类型移到文件末尾」的回灌建议**：该建议只有风格理由，违反 `AGENTS.md §1.1`，且 B 把 `DisplayID` 放在 `SpaceID` 旁边比放在 `WindowLayer` 之后分类更合理 |
| `layout` RPC+CLI 接线 | agy `ab41ea1` | pi `a5ad0ef` | B 的 `printUsage()` 把 `layout <orient>` 误写成 `layout <dir>`（从 `swap <dir>` 复制残留）；B 未校验 `args.count == 1`，`layout horizontal extra` 静默吞掉多余参数；B 在 `Server.swift` 加了冗余 wrapper。**A 反过来吸收了 B 的专用 `layoutUsage` 常量、单层 ratios 断言、逐层 id 断言**（`2b06f3c`） |
| `swap` RPC+CLI 接线 | pi `e89966b` | agy `f0833e0` | 词表位置（B 独立 `DirectionWords.swift`，A 塞进 `ContainerNode.swift`）+ 测试守卫（B 锁死 `allCases` 无 `swapDirection`、测首字母大写全排列、测纯数字 ID 不被误判）。**两版都有 RPC 派发层零测试覆盖的缺口**（变异 M2/M4 全绿），属 `spool` 目标隔离的架构限制 |
| 切 Space 跳过重绘 | pi `d02322f` | agy `2b6494c` | A 的 `hideAllProxies` / `discardProxy` 不清理「上次应用记录」，暂停后恢复会跳过已 orderOut 的代理 → 空容器（实测 `shouldSkip(... currentFrame: offscreenRect) == true`）；A 把测试闭包塞进生产 API；A 在变异 M4 下 117 条测试全绿（漏测四项相等判定） |

两个胜出版本合并前都吸收过落选方的优点：`1def9db`（去掉祖先链遍历里冗余的 `findNode`）、`ea9d17a`（`LayoutEffect` 加 `Sendable`）。

### 记录一条协调者的判断失误

协调者曾要求 `redraw-b` 补两条「缺失的测试」（`hideAllProxies` / `discardProxy` 的记录清理）。
独立审核查出这两条与基线已有的 `proxyTeardownDropsRecords`（`LayoutSkipTests.swift:386-414`）完全重复，
增量断言也被 `firstPassAlwaysApplies`（`:62-81`）覆盖；变异测试下基线测试同样变红，新测试无独占防御力。
已让 `redraw-b` 删掉，只保留 `Sendable`。

**教训：派「补测试」任务之前必须先读现有测试文件。**

### 已实测的平台事实（省得重新查）

`SLSCopyManagedDisplaySpaces` 本机实测（2026-11-08 重测；完整报告 `/tmp/report-display-probe.md`）：

```text
顶层：CFArray，1 个元素（= 显示器数）
显示器字典的 3 个 key：
  Display Identifier = CFString "37D8832A-2D66-02CA-B9F7-8F30A301B230"
  Current Space      = CFDictionary（与 Spaces 里当前活跃那个同源）
  Spaces             = CFArray，2 个元素：
    Space #0: id64=1   type=0  uuid=""（空字符串）
    Space #1: id64=368 type=4  uuid="1144E751-50A9-456A-A165-FD349E0CA70C"
嵌套（不是顶层 Space）：WallSpace 里 id64=369 type=6；TileSpaces 里 id64=370 type=5
```

**ID 空间已确认统一**：`SLSGetActiveSpace(cid)` 返回 368，等于 `Current Space["id64"]`，
也等于 `SLSCopySpacesForWindows` 返回的 space id。所以 `SpaceID(UInt64)` 能同时用于这三条路径。

- `DisplayID` 包 `String`（**已实现**，`Sources/SpoolKit/Models/Identifiers.swift`）。
  `CGDisplayCreateUUIDFromDisplayID` 转出的字符串与 `Display Identifier` **逐字相等**，
  反向 `CGDisplayGetDisplayIDFromUUID` 也能转回 —— 所以不必依赖私有接口取字符串。
- `SpaceID` 包 `UInt64`，用 `id64`。**旧记录说「全屏 Space 的 uuid 是空字符串」是错的**（已实测更正）：
  主桌面 Space 的 uuid 才是空字符串，全屏 Space 有有效 UUID。不要用 `uuid` 作主键。
- `SpaceType` 只对实测过的 `0`（`userDesktop`）和 `4`（`fullscreenApp`）给命名，其余全部 `.other(Int)` 兜底。
  **不要**给 `2`/`5`/`6` 加具名 case —— 它们在本机顶层 `Spaces` 里从未出现（`6`/`5` 只见于嵌套子字典）。
- **只测过单屏。** 多屏下这 4 项仍未验证：顶层数组排序规则、副屏默认 Space 的 uuid 是否为空、
  多屏时 `SLSGetActiveSpace` 返回哪块屏、屏幕拔插时的 Space 迁移行为。做第 6 项前若能量到多屏数据应先测。

---

## 6. 真机全功能验证清单（**这是现在唯一剩下的工作**）

代码层面能做的都做完了。下面是**操作者明确要求「全部功能完成后一次性在真实桌面上实测」**的清单，
第二任协调者已把它整理成 12 条可执行的检查项。**谁接手谁做这件事。**

### 6.1 原始清单（第一任协调者列出的 6 项）

1. **配置文件四种情况**：不存在 / 部分字段 / 非法值 / 完整
2. **方向键到边停住**（`focusWrapping` 默认 `off`）
3. **固定尺寸窗口拖宽后真实窗口回来**（System Settings 是典型例子）
4. **浮动窗口**：`⌥⌘F` 进浮动层、`⌥⌘G` 回平铺、`⌥⌘V` 切换、`⌥⌘M`/`⌥⌘R` 移动缩放
5. **气泡底板、分割把手、拖拽交换**在拆分重构后是否还正常
6. **切 Space 不再重绘代理窗口**

### 6.2 Lua 配置改造新增的 3 项

7. **旧格式 `init.lua` 静默回退**：把 `~/.config/spool/init.lua` 换回 Rust 时代的
   `spool.setup{...}` 格式，起 daemon，确认行为是「在 `attempt to index a nil value (global 'spool')`
   处失败 → 整份回退内置默认 → 不崩」。**注意这条会静默发生，用户不主动查不会知道**（操作者已接受，见 `docs/LUA_CONFIG_DESIGN.md` §5bis）。
8. **`spool config reset` 的备份**：先手改 `init.lua`（例如把 `gap` 改成 99），跑 `spool config reset`，
   确认 ①`init.lua.bak` 生成且内容是改过的版本 ②`init.lua` 变回默认 ③重跑一次覆盖旧 `.bak` 不报错。
9. **改键位生效**：改 `init.lua` 里某条 `chord`（例如把 `focusLeft` 从 `cmd+alt+h` 改成 `alt+h`），
   重启 SpoolApp，确认新键位生效、旧键位不再响应。

### 6.3 本轮修复的回归项 3 项

10. **`spool quit` 恢复窗口**（D1）：让一个窗口进入代理状态（打开 System Settings + 再开一个窗口挤窄它），
    `spool quit`，确认它回到屏幕内。**同时验 SIGINT**：同样场景下按 `Ctrl+C`，行为应相同。
11. **`retile` 不动浮动窗口**（D2）：一个窗口 `spool toggleFloating` 成浮动，`spool retile`，
    确认 `spool status` 报 `tiled=1 / floating=1 / managed=2`（不是 3），且浮动窗口坐标没变。
12. **非标准小窗口不被纳管**（D4）：确认 `spool status` 的 `floatingWindows` 里没有
    32pt 工具条（Orca 的顶栏 `wid=22776` 是典型例子）。

### 6.4 本次真机验证必须遵守的三条

1. **拿 `/tmp/spool-realcheck.lock` 的 mkdir 锁**（虽然现在没有别的车道，但保持习惯）
2. **不许写无界日志** —— 曾经有 worker 把 45 GB 写进 `/tmp` 把整机磁盘写满（`AGENTS.md` 第 4 节）
3. **结束前核对窗口都回到屏幕内**，如果留下离屏窗口必须手动拉回并在报告里写明

---

## 7. 我踩过的坑（避免重复）

1. **任务书里的「≤ 2 个注入闭包」是我拍的，判错了。** 391 行 3 依赖的类型是健康的，194 行 12 依赖的才不健康。**数量不是判据，形态才是。** 已写进 `AGENTS.md §1.1`。
2. **让 agent 自己审自己的实现** —— 违反实现/审核分离。有一次 agy 审 agy，报告没被质疑。
3. **任务书背景和测试要求冲突时**：`SpaceID` 那次我写「照抄 `WindowID`」，但 `WindowID` 的 Codable 是对象而测试要求裸数字。**测试要求优先于背景描述**，以后要明确写这个优先级。
4. **`flip-orient` 的测试 7 我写错了参数**（应该是 `.vertical` 不是 `.horizontal`），agent 问出来了。
5. **一口气把两个功能塞进一个任务书**（swap + layout 全塞），被操作者批评粒度太粗，已重拆。

### 第二任协调者踩的坑（2026-11-08 → 11-10）

6. **worker 会卡在 reasoning 循环里，而且它留下的代码往往是完整的。**
   实测 3 次：`lua-core-b` 卡 4.5 小时、`fix-d4-b` 卡 21 分钟、`lua-config-cli-a` 卡 74 分钟。
   **三次都是「代码已写完、只差收尾」**。症状：`worker-list` 显示 `state: ready`、`liveness: unverifiable`，
   transcript 里最后几条是同一决策的反复自我推翻（「Option A vs B. Let's think...」）。
   **处置固定为四步**：停掉 → 检查它留下的代码能不能编能过 → 重新拉起 → 只让它收尾（禁止再改设计）。
   任务书里加一句「不要再重构、目标是把这个已经能用的东西交出来」有效。

7. **`/tmp` 被写爆过一次。** 某个 worker 把探测输出重定向到 `/tmp/l5-live.txt`，该文件涨到 **45 GB**，
   把整机可用空间从 92 GB 压到 116 MB，导致后续所有写入失败（包括 agent 自己的任务书落盘）。
   **已写进 `AGENTS.md` 第 4 节**：所有重定向必须加 `| tail -N` 或 `| head -c`，禁止 `tail -f`，
   交付前自己 `du -sh /tmp/*` 核对。

8. **我自己误判过两次，都被 agent 或实测纠正。**
   - 我说「Orca 主窗口（1470×923）被判成浮动，说明标准窗口分类也错了」。
     诊断 agent 实测证明：**Orca 主窗口分类是对的**（全屏 → `.ignored`），
     真正被误纳管的是它的 **32pt 工具条 `wid=22776`**。
   - 我要求 `redraw-b` 补两条「缺失的测试」，独立审核查出那两条与基线已有的
     `proxyTeardownDropsRecords` 完全重复，且增量断言也被 `firstPassAlwaysApplies` 覆盖。
     **教训：派「补测试」任务之前必须先读现有测试文件。**

9. **我给 `lua-config` 指定的「方案 B」定义和 agent 的实现不一致。**
   我定义的是「放 `Sources/SpoolKit/Resources/`」，pi 用的是「留仓库根目录 + `.copy("../../config")`」。
   两者都是单一真相，**是合法变体而不是错误**，但我在报告里一度判它是「不符合方案 B」。
   **教训：任务书里给方案字母编号时，要么写清判据（不是路径而是「只有一份」），要么不编号。**

10. **不是所有任务都能抽成 A/B。** 诊断类任务（`diagnose-d4`、`display probe`、`realcheck`）
    派单车道就够，而且质量很高 —— 它们纠正过我的判断，还挖出了我没预料的次级现象
    （`pcall` 吞掉预算中止、hook tick 对齐问题）。**A/B 用于「有多个合理实现路径」的任务，不用于「去查清事实」。**

---

## 8. 你的第一步

1. 读 `AGENTS.md`（尤其 §1.1）、`docs/DESIGN_SPEC.md`、`docs/I3_FLOATING_WINDOWS.md §9`
2. `git log --oneline -20` 看最近的提交
3. 检查还有哪几条车道在跑：`orca orchestration worker-list --json`
4. 按第 4 节的现状接手正在进行的工作
5. 按第 5 节的待办队列推进

**三条铁律，缺一条都算没接手：**

1. **所有改动都要 A/B**（两个 agent、两个 worktree、同一份任务书）
2. **粒度要细**（一个任务只做一件事，不许把两个功能塞进一份任务书）
3. **判据要有出处**（`AGENTS.md §1.1`；禁止拍数字）
4. **代码 review 必须开独立 agent，协调者自己不做 review**

---

## 9. 交接时的即时状态（2026-11-07 交接时快照）

**以下内容是交接那一刻的状态。你接手时应该先 `git log --oneline` 和 `orca orchestration worker-list --json` 核实，因为这份快照可能已经过时。**

### 四份产出的最终结局（2026-11-08 已全部处理完毕）

| 车道 | commit | 测试 | 结局 |
| :--- | :--- | :--- | :--- |
| `flip-orient`（agy） | `3a0fefb` | 115 | ❌ 落选，已删除 worktree 与分支 |
| `flip-orient-b`（pi） | `effef4e` | 115 | ✅ 胜出，已合并为 `917e3b7`，吸收优点后为 `4030e8c` |
| `redraw-a`（agy） | `2b6494c` | 117 | ❌ 落选，已删除 worktree 与分支 |
| `redraw-b`（pi） | `d02322f` | 129 | ✅ 胜出，已合并为 `c93006e`，吸收优点后为 `ea9d17a` |

两条落选结果都与上一任协调者的初步判断一致，但**理由被独立审核改写了**（见第 5 节裁决表）：
`setOrientation` 的胜负关键不是"注释写得好不好"，而是测试 7 在两段式写法下的变异检出能力；
切 Space 的胜负关键不是"测试条数 129 vs 117"，而是 A 在 `hideAllProxies` 上漏清记录造成的空容器缺陷。

### 【已归档】第一任协调者当时倾向 `flip-orient-b` 的理由

1. 注释写明「用 raw enum case 而不是 `ContainerNode.split()` 工厂，否则 ratios 会被重新归一化」
2. 测试 7 写成两次调用：先验 `.horizontal` 返回 `false`（noop），再验 `.vertical` 返回 `true` 且**内部 vsplit 不翻转** —— 直接证明「链的起点是 target 不是 focused」
3. `flipped()` / `rebuilding()` 抽成 `private static`

### 【已归档】第一任协调者当时倾向 `redraw-b` 的理由

| 维度 | redraw-a | redraw-b |
| :--- | :--- | :--- |
| 测试 | 117（+9） | **129（+21）** |
| 相等性抽象 | 直接比较 `WindowTileState` + 特判 `.normal`/`.centered` 互等 | **引入 `LayoutEffect` 记录型，把「pass 到底写了什么」类型化** |
| AX 读策略 | 读整个 `window.frame` | **只在记录匹配时才读；停靠中的窗口只读 `position` 不读 `size`** |
| proxy 幂等 | 做了 | **主动不做，理由：外层跳过之后是死代码** |

三条都是实质差异，不是风格偏好：

1. **`LayoutEffect` 抵抗腐化。** redraw-a 靠特判达到相同效果，但每加一种 state 就要多一个特判分支；`LayoutEffect.init(_ state:)` 是穷尽 switch，漏了编译器报错。
2. **停靠窗口只读 position 是对的。** 停靠窗口的尺寸归快照 worker 管（worker 按 `bestCaptureSize` 自己调），拿尺寸差异判断「窗口被移动了」是误判。
3. **不留死代码。**

### 这两组 A/B 的最终裁决（第二任协调者执行完毕）

| 组 | 胜出 | 落选 | 判据（独立审核给出，不是协调者偏好） |
| :--- | :--- | :--- | :--- |
| `setOrientation` | pi `effef4e` | agy `3a0fefb` | 变异 M1 下 B 的测试 7 变红、A 的仍绿 |
| 切 Space 跳过重绘 | pi `d02322f` | agy `2b6494c` | A 的 `hideAllProxies` / `discardProxy` 不清理记录；A 在变异 M4 下 117 tests 全绿 |

### 【已归档】当时的审核攻击点清单（供写新任务书时参考）

**`setOrientation`：**

- noop 路径是不是真的提前 `return`（不是翻两次回来）—— 让审核者用变异测试验证
- 「目标 = 焦点最近**祖先** split」是否正确，特别是焦点停在 split 上时
- 用 raw enum case 保留 ratios，验证翻转后 `ratios` 是否 byte-for-byte 不变
- 测试 2（noop 不改树）的断言是否真的能区分「没改」和「改两次回来」

**切 Space 跳过重绘：**

- `.normal` 与 `.centered` 判为相等是否安全（`containerRect` 不参与比较会不会漏）
- **`currentFrame` 为 `nil` 时 `shouldSkip` 会返回什么** —— 这是 redraw-a 的一个潜在漏洞，`nil` 意味着「读不到，不知道窗口在哪」，此时跳过可能导致窗口永远回不来
- redraw-b 的 `liveWindowIsInPlace` 在 `liveFrame` 为 `nil` 时返回 `false`（强制 apply），确认这个行为
- 停靠窗口只比较 origin 不比较 size —— 确认快照 worker 真的会自己调尺寸，否则窗口尺寸会失控
- 三份测试是否「真测行为」而不是断言自己刚写的内部字段（**用变异测试验证**：删掉实现代码，测试是否变红）

### 已知的遗留问题（交接前就有）

- `WindowModel`（245 行）和 `FocusController`（397 行）仍是两个大类型
- `LayoutApplier` 拆分后成了无状态命名空间
- 拆分的五条边界条件是从控制流论证的，没有测试
- **同 App 浮动窗口 Z 序**：聚焦平铺窗口会让浮动窗口掉到下面（10/10 复现），5 种 AX 顺序都无法同时满足「浮动在上 + 焦点在平铺」→ 已知缺口，见 `docs/I3_FLOATING_WINDOWS.md` §9
- **多屏**：`SpaceTrees` 的 `treesBySpace` 把不同屏的 Space 混在一起，`adoptSpace` 的播种逻辑在多屏下会抢窗口

### 第 6 节的「尚未验证的行为」清单不变

**操作者要求：等全部功能完成之后再一次性在真实桌面上实测。** 不要提前开始验证，先把队列里的功能做完。
