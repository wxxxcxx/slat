# 排查：在非第一个 Space 的全屏窗口操作时跳回第一个 Space

Status: root-caused（第三次尝试；前两轮因推理网关 524 中断，成果未落盘）
Date: 2026-11-23
Branch: `wxxxcxx/spool-space-jump`

## 用户报告

在其他 Space（非第一个 Space）的**全屏窗口**里操作时（例如点菜单），有时会自动跳回**第一个 Space**。

## 已知线索（上一轮遗留，尚未验证）

上一轮读过 / 初步看过、结论未落盘的文件：

- `crates/spool-platform/src/system_standin.rs`（替身窗口 NSWindow、level、collectionBehavior）
- `crates/spool-platform/src/focus_backdrop.rs`
- `crates/spool-platform/src/system_desktop.rs`（`SpaceSwitching`）
- `crates/spool-platform/src/skylight.rs`
- `crates/spool-platform/src/system_window_writer.rs`
- `SpoolApp` 的 AppDelegate

已 grep 过的关键词：`fullScreen`、`collectionBehavior`、`activate`、`CGSSet*`。

**主导假设**：Spool 自己的窗口（替身、焦点遮罩、popover）在某个不活跃的 Space 上
order front / 提升 level / 触发 activate，把 WindowServer 拉回那个 Space。

**待说清的关键问题**：

1. 这条链上到底哪一步会移动当前 Space：
   - `NSWindow.orderFrontRegardless`
   - `collectionBehavior` 的 `canJoinAllSpaces` / `moveToActiveSpace`
   - `NSRunningApplication.activate`
   - CGSSpace 私有 API
2. 为什么只在**全屏窗口**里操作时发生？

## 已有相关 spec（待读）

- `.scratch/space-isolation/spec.md` + issues `01-focus-backdrop-per-space`、`02-focus-backdrop-follows-focused-space-display`
- `.scratch/standin-spaces/spec.md` + issues `01-standin-hidden-from-mission-control`、`11-preserve-stand-ins-across-space-switches`
- `.scratch/floating-layer/spec.md`
- `.scratch/focus-navigation/spec.md`

## 计划 / 待做实验

- [ ] 读上述 spec，确认既有设计对 Space 归属的约定
- [ ] 定位所有窗口创建处的 `collectionBehavior` / `level` / `orderFront*` / `makeKeyAndOrderFront` / `activate`
- [ ] 定位 fullscreen 相关分支（是否对全屏窗口做了特殊处理）
- [ ] 区分两类"跳 Space"：`activate` 引起的系统自动切换 vs CGSSpace 显式切换
- [ ] 确定"只在全屏"的机制解释

## 阶段记录 1：代码路径勘察（2026-11-23）

### 窗口 collection behavior 的真相（推翻旧假设的一部分）

`crates/spool-platform/src/presentation.rs:48-60` 把 `PresentationCollectionBehavior` 映射为
`NSWindowCollectionBehavior`。三种产品窗口（替身、焦点底板、交互覆盖）的默认值都在
`crates/spool-domain/src/presentation.rs`：

| 窗口 | spec 行 | transient | ignoresCycle | canJoinAllSpaces | level |
| --- | --- | --- | --- | --- | --- |
| 替身 StandIn | `presentation.rs:63-67` | true | true | **false** | Normal |
| 焦点底板 FocusBackdrop | `presentation.rs:95-99` | true | true | **false** | BelowNormal(1) |
| 交互覆盖 Interaction | `presentation.rs:218-222` | true | false | **false** | Floating |

**结论：没有任何产品窗口使用 `canJoinAllSpaces` 或 `moveToActiveSpace`。**
`moveToActiveSpace` 在整个仓库根本没有被映射（`presentation.rs` 只 union 三个 flag）。
所以「窗口被设为加入所有 Space」这一支**排除**。

### 会真正移动当前 Space 的两个原语

1. `crates/spool-platform/src/skylight.rs:225-249` `switch_space()` →
   `SLSManagedDisplaySetCurrentSpace`（私有 API，显式切 Space）。
   调用者（`grep` 结果）只有 `engine_host.rs` 的：
   - `:1147` `switch_space_target`（用户命令）
   - `:1449` 容器跨 Space 移动且 `follow`（用户命令）
   - `:1507` `restore_follow_source`（上一命令的失败回滚）
   全部是**命令驱动**，tick 不会调用。暂排除「Spool 主动切回 Space 1」。

2. `crates/spool-platform/src/system_window_writer.rs:114-136` `activate()` →
   `crates/spool-platform/src/appkit.rs:97-101` `activate_application()` →
   `NSRunningApplication.activateWithOptions(.ActivateAllWindows)`。
   **`ActivateAllWindows` 会让系统切到该 App 窗口所在的 Space**（这是 macOS 的
   "activate app → 跟随到它窗口的 Space" 语义）。这是最可疑的"被动切 Space"来源。

### tick 驱动的窗口原语（候选）

- 替身每次 `present()` **无条件** `orderFrontRegardless()`：
  `crates/spool-platform/src/system_standin.rs:356`。
- 焦点底板 `present()` → `orderFront(None)`：`crates/spool-platform/src/focus_backdrop.rs:160`。
- 二者都是 `.transient`、非 `canJoinAllSpaces`、各自绑定单 Space。

### 已确认的架构约束（spec）

- `space-isolation/spec.md` §1.4/§1.5：替身/底板必须单 Space 亲和，**不得**
  `canJoinAllSpaces`，切 Space 不主动 `orderOut`。
- §4.4：原生全屏 Space 上的窗口**不接管**。
- §7：点替身时要把焦点交给真实窗口（唤醒 App + AX main/focused）——这里会走 activate。

## 下一步

- [ ] tick 路径里是否有可能调用 `writer.activate`（重点：focus 检查、观察回调、stand-in 点击）
- [ ] `.transient` 在「其他 App 全屏 Space 激活时」的窗口服务器语义
- [ ] `KnownSpaces` 对 fullscreen Space 的处理
- [ ] 建立可跑的反馈回路

## 阶段记录 2：真机日志证据（2026-11-23）

### 数据源

- daemon 结构化日志：`/tmp/spool-daemon.log`（默认 `SPOOL_DAEMON_LOG`），
  2662 行，覆盖 2026-11-23 15:00–20:20，用户当天真实使用。
- `spool status`（只读）：当前显示器 Spaces `[1, 3794]`，Current `#1`。
  说明 **3794 是第二个普通桌面 Space**；日志里 3761/3765/3782/3787/3586 等
  是期间出现过的其它 Space（含全屏 Space）。

### 日志事实

1. **157 次 `space changed` 事件**。其中 **54 次是切到 Space 1**。
2 . 几乎每一次 `space changed` 的前一条 reconcile 原因都包含 `ApplicationActivated`
   （系统 `NSWorkspaceDidActivateApplicationNotification`）。也就是说：**是"某个 App 被激活"
   导致 macOS 切到了该 App 窗口所在的 Space**，而不是 Spool 主动 `switch_space`
   （Spool 主动切换会留下 hotkey_action 记录）。
3. **54 次跳到 Space 1 中，52 次前后 ±3s 内没有任何 Spool hotkey/RPC 动作**
   （只有 2 次与 `toggleFloating`/`reconcile` 相邻）。所以不是用户按了 Spool 快捷键。
4. 反复出现 **1 ↔ 3765**、**1 ↔ 3794** 的 2–10 秒往返：用户在别的 Space 操作被弹回 1，
   再手动切回去，再被弹回。这正是用户描述的现象。
5. `engine loop reconcile` 里 `SpaceChanged` 与 `ApplicationActivated` 同时出现的模式，
   说明激活与切 Space 是同一批事件。

### 已确认的激活原语

- `NSRunningApplication.activateWithOptions(.ActivateAllWindows)`
  （`crates/spool-platform/src/appkit.rs:97-101`，被 `system_window_writer.rs:116` 调用）。
- 公开文档确认：激活是否切换 Space 取决于系统设置
  "When switching to an application, switch to a Space with open windows"（默认开）。

### 关键的结构性发现：跨 Space 的替身会被保留，但不再刷新

- 快照线程每 ~500ms 为每个受管窗口产出 `Ready` 帧；
  `ManagedStandIns::drain_events()`（`crates/spool-daemon/src/standin_host.rs:178-222`）
  在 **每个 tick**（`engine_host/reconcile.rs:117`）消费这些事件，但对
  `!visible_windows.contains(id)` 的事件直接 `continue`，不再刷新。
- `set_visible_windows()` 每趟 `sync_visible_spaces` 按**可见 Space 的 Window Chain**
  重设这个集合。
- `retain_managed_standins()`（`engine_host.rs:2935-2942`）用
  `engine.tiling_window_ids()`（**所有 Known Space 的 Window Chain**）作为保留集合，
  所以其它 Space 的替身仍保留在 `presented_rects` 里、窗口不被销毁，只是不再刷新。
- `SystemStandInPresenter::present()` 结尾**无条件**
  `window.orderFrontRegardless()`（`system_standin.rs:356`），但现在主要由当前可见
  Space 的布局与刷新触发。
- 结论：**不再有"其它 Space 的替身每 500ms 被重新 order front"的现象。**
  早期实测里的 order-front 本来也不是 Space 切换的原因——因果方向由阶段记录 3
  独立证明，与本节描述无关。

## 阶段记录 3：因果方向判定（关键）

对全部 54 次"跳到 Space 1"，用统一日志（`/usr/bin/log show --info --debug`）
查 daemon 进程的 WindowServer `AppVisible` / `AppDrawing` assertion 时间，计算与
daemon `space changed` 事件的**有符号时差**：

- **27 次落在 +0.05 ~ +0.16 s（切换之后）** —— 密集簇在**之后**。
- 24 次落在 -0.1 ~ -3.7 s（切换之前），但分散、无 0–0.5s 密集簇，
  更像"上一次可见性事件"或周期性刷新。
- 3 次窗口内没有。

**结论：Spool 窗口在 Space 1 变得可见，是 Space 切换的*结果*，不是原因。**
上一轮的主导假设（"Spool 窗口 order front 把 WindowServer 拉回去"）**被时间方向推翻**。

另外：`spool-system-probe` 在 20:18–20:20 运行；20:19:11 那次跳转前 3.5s，
统一日志明确记录 `spool-system-probe ... BringFrontModifier: pid=13587`、
`role: UserInteractiveFocal`、`SetFrontProcess ... (SpoolSystemProbe)`。
**该次跳转是测试探针把自己带到前台造成的，属于测试污染，不是产品缺陷。**

## 阶段记录 4：剩下的候选（按可信度）

### H1（最可能，Spool 侧）：`NSRunningApplication.activate` 引发的系统 Space 切换

- 日志每次跳转前都有 `ApplicationActivated`，而 Spool 的**显式**切 Space
  （`SLSManagedDisplaySetCurrentSpace`）从未被调用（只有 1 次 `switchSpace` 热键，
  且失败）。所以跳转是"某 App 被激活 → macOS 跟随到它的 Space"。
- 仓库里唯一能让 Spool 触发 App 激活的原语是
  `writer.activate` → `NSRunningApplication.activate(.ActivateAllWindows)`
  （`system_window_writer.rs:114-136`）。
- 该原语的调用点包括命令与**指针命中替身**（`interaction.rs:141-145`）。
  指针路径**没有任何 Space 守卫**：`stand_in_at` 按所有 Space 的 `presented_rects`
  命中，命中即激活（旧版本的 `tree.find_leaf` 过滤已在 main 上移除）。
- 另有一个让引擎状态偏离可见 Space 的来源：`check_and_update_focus`
  （`engine_host.rs:2742-2772`）会把 `engine.current_space` 改成
  **AX 焦点窗口所在的 Space**，而不管系统当前可见 Space。它会让"以为在同一 Space"
  更容易发生，但不是指针激活的必要条件。
- 因此只要点击落在其它 Space 的替身矩形上就会 `activate_window` →
  系统切到该替身所在的 Space。这解释"sometimes"与"点击"。

### H2：非 Spool 原因 —— 用户/系统自身的 App 激活

- 多数跳转前后 6s 内统一日志**没有**任何 `BringFrontModifier`（程序化置前），
  说明多数激活是用户点击（Dock/窗口/菜单栏）或系统发起。日志无法区分
  "用户点了别的 App"与"Spool 激活了某 App"。

### H3：测试/探针污染（已证实至少 1 次）

- 见上。

## 排除项

- `canJoinAllSpaces` / `moveToActiveSpace`：仓库未使用（见上表）。
- tick 路径主动调用 `writer.activate`：**未发现**。所有 `writer.activate` 调用点都在
  用户命令（Focus / ToggleFloating）、显示器聚焦命令、容器跨屏移动，或**指针命中替身**
  （`engine_host/interaction.rs:141-145`）里。**注意**：旧版本曾用
  `engine.model().tree.find_leaf` 过滤替身命中，但该守卫在 main 上已被移除；现在
  `stand_in_at` 按所有 Space 的 `presented_rects` 命中，命中即激活——这正是路径 B。
- `set_application_hidden`（会 `unhide()`，有激活风险）：**无 production 调用方**。

---

# 最终结论（根因与修法）

## 一句话根因

Spool 交焦点用的是 `NSRunningApplication.activate(.ActivateAllWindows)`
（`crates/spool-platform/src/appkit.rs:97-101`，由
`crates/spool-platform/src/system_window_writer.rs:116` 调用）。这个方法会让 macOS
**切到被激活 App 的窗口所在的 Space**。而 Spool 的受管窗口**全部在第一个 Space**，
所以只要 Spool 在任何别的 Space（尤其全屏 Space）里执行一次激活，用户就被拉回第一个 Space。

## 决定性证据

`spool tree`（2026-11-23 20:45，实时只读）：

```text
Space #1    t:281474976710656 ... 6 个受管窗口 (177815, 174950, 74, 180012, 174707, 156772)
Space #3761 (no tiling containers)
Space #3765 (no tiling containers)
Space #3794 (no tiling containers)
```

**唯一有受管窗口的 Space 就是 #1。** 因此任何一次 Spool 驱动的 App 激活，目标窗口都在
#1，系统必然切回 #1 —— 这解释了"为什么总是**第一个** Space"。

配合前面阶段记录：

- 54 次跳到 Space 1，几乎每次同批 reconcile 原因都含 `ApplicationActivated`；
  Spool 自己的 `SLSManagedDisplaySetCurrentSpace` 从未被调用（唯一一次 `switchSpace`
  热键还失败了）。→ 跳转是**激活**造成的系统切 Space，不是 Spool 显式切。
- Spool 窗口可见性 assertion 的密集簇在跳转**之后** +0.05~0.16 s。→ 上一轮"窗口
  order front 把 WindowServer 拉回去"的假设被**因果方向**推翻。
- daemon 处理事件相对真实切换平均滞后约 **2 s**（`spool status`：max loop 1506 ms、
  240 次 overrun）。→ "切 Space 时引擎状态会滞后"成立。

## 两条触发路径

### A. 命令路径（无竞态，最直接）

`EngineCommandResult::Focused` / `ToggledFloating` → `activate_window`
（`crates/spool-daemon/src/engine_host.rs:446-466`、`:424-442`、`:2794-2798`）。

可达入口：
- 全局热键：`crates/spool-daemon/src/hotkey_router.rs:7-17`。
- **状态栏菜单**：`Sources/SpoolAppCore/AppDelegate.swift:757-794` 的
  Focus Left/Right/Up/Down/Parent/Child/Floating/Tiling 全部 `send(.focus, ...)`。
- CLI `spool focus ...`（`crates/spool-cli/src/lib.rs:156-163`）。

这条路径**不写 `hotkey_action` 日志**，与"52/54 次跳转前后没有热键记录"吻合。
用户说的"点击菜单之类"很可能就是点了 Spool 自己的状态栏菜单项（或菜单快捷键）。

### B. 指针路径（解释 "sometimes"；全屏是最容易撞上的场景之一）

全局 mouse-down（`system_event_sources.rs` 的 global monitor）→
`begin_pointer_interaction`（`crates/spool-daemon/src/engine_host/interaction.rs:110-146`）
→ `standins.stand_in_at(point)` 命中替身 → `focus_window_in_current_space` +
`activate_window` + `present_focus_backdrop`（`interaction.rs:141-145`）。

**成因：替身命中缺少 Space 守卫。** `stand_in_at` 按所有 Space 的 `presented_rects`
命中；`begin_pointer_interaction` 在命中后不做任何 Space 校验就直接激活该替身对应的
真实窗口。受管窗口都在 Space #1，于是激活把用户拉回 #1。（旧版本曾用
`engine.model().tree.find_leaf` 过滤，该守卫在 main 上已被删除。）

**adopt 滞后是加重条件，不是成因。** 引擎状态越旧，越容易在别的 Space 上"以为"
点到了替身；但即使引擎状态完全新鲜，只要没有 Space 守卫，点击落在其它 Space 的
替身矩形上照样激活。**全屏只是最容易撞上旧替身矩形的场景之一，不是唯一场景。**

此外 `check_and_update_focus`（`crates/spool-daemon/src/engine_host.rs:2742-2772`）会把
`engine.current_space` 改成"AX 焦点窗口所属 Space"，**不检查该 Space 是否可见**，
也可能把引擎的当前树拉回 #1；这是加重条件，不是指针激活的必要条件。

> 本节是排查阶段（owner 决策前）的原始建议。最终口径以
> [`.scratch/space-activation/spec.md`](../space-activation/spec.md) 为准：
> 跨 Space 的命令路径改为显式 `switch_space`，第 4 条的全屏特判已被 owner 决策 3 否决。

1. **`crates/spool-platform/src/appkit.rs:97-101`**（以及 probe 版 `:77-81`）
   去掉 `.ActivateAllWindows`（它会把该 App **所有**窗口抬到前台，放大了跨 Space 风险），
   改用空 options；并在激活前确认目标窗口所在 Space == 当前可见 Space，否则不激活。
2. **`crates/spool-daemon/src/engine_host/interaction.rs:141-145`**
   给替身命中补上**实时 Space 归属**守卫（当前完全缺失）：
   `desktop.spaces_of_window(window_id)` 必须包含 `desktop.active_space()`
   （或 `displays()` 报的 current_space）。并在 `begin_pointer_interaction` 入口同步
   重读当前 Space；这道守卫同时消除 adopt 滞后窗口。
3. **`crates/spool-daemon/src/engine_host.rs:2742-2772`**
   `check_and_update_focus` 不得把 `engine.current_space` 设成任何显示器上**不可见**的 Space。
4. ~~（防御）焦点窗口 `is_full_screen` 时，跳过替身命中与指针激活。~~
   **已被 owner 决策 3 否决**：不做全屏特判，改由实时 Space 守卫覆盖。
5. **回归测试的 seam**：`begin_pointer_interaction` 已有 `TestDesktop` 注入
   （`crates/spool-daemon/src/engine_host/tests.rs`），可断言"替身属于不可见 Space 时点击
   不产生 activate"。这是能钉住该缺陷的正确 seam。

## 无法在本机验证的部分

- 每次复现时究竟哪一次 `writer.activate` **成功**触发了切换：成功的 activate 不写日志，
  且 daemon 日志时间戳滞后约 2 s。
- 用户那次"点菜单"是否真的落在替身矩形内（需要复现时插桩）。
- 关闭 Spool 后同样操作是否仍会跳（用于区分 Spool 与 macOS/用户自身激活）。
- 54 次跳转里混有正常切 Space 与测试探针（20:19:11 已证实为 `spool-system-probe` 置前）。

## 决定性实验（建议在真机做，临时插桩，不提交）

- 在 `begin_pointer_interaction` 命中替身时记录
  `(point, standin_id, engine.current_space, desktop.active_space())`。
- 在 `SystemWindowWriter::activate` 成功前记录
  `(window, pid, target_spaces, active_space)`。

复现一次即可分辨路径 A / B，并验证修法 2 是否消除跳转。
