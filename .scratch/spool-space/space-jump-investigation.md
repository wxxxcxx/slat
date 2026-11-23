# 排查：在非第一个 Space 的全屏窗口操作时跳回第一个 Space

Status: investigating（第三次尝试；前两轮因推理网关 524 中断，成果未落盘）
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
| 交互覆盖 Interaction | `presentation.rs:142-146` | true | false | **false** | Floating |

**结论：没有任何产品窗口使用 `canJoinAllSpaces` 或 `moveToActiveSpace`。**
`moveToActiveSpace` 在整个仓库根本没有被映射（`presentation.rs` 只 union 三个 flag）。
所以「窗口被设为加入所有 Space」这一支**排除**。

### 会真正移动当前 Space 的两个原语

1. `crates/spool-platform/src/skylight.rs:225-249` `switch_space()` →
   `SLSManagedDisplaySetCurrentSpace`（私有 API，显式切 Space）。
   调用者（`grep` 结果）只有 `engine_host.rs` 的：
   - `:457` `switch_space_target`（用户命令）
   - `:794` 容器跨 Space 移动且 `follow`（用户命令）
   - `:856` `restore_follow_source`（上一命令的失败回滚）
   全部是**命令驱动**，tick 不会调用。暂排除「Spool 主动切回 Space 1」。

2. `crates/spool-platform/src/system_window_writer.rs:123-137` `activate()` →
   `crates/spool-platform/src/appkit.rs:97-101` `activate_application()` →
   `NSRunningApplication.activateWithOptions(.ActivateAllWindows)`。
   **`ActivateAllWindows` 会让系统切到该 App 窗口所在的 Space**（这是 macOS 的
   "activate app → 跟随到它窗口的 Space" 语义）。这是最可疑的"被动切 Space"来源。

### tick 驱动的窗口原语（候选）

- 替身每次 `present()` **无条件** `orderFrontRegardless()`：
  `crates/spool-platform/src/system_standin.rs:262`。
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
  （`crates/spool-platform/src/appkit.rs:97-101`，被 `system_window_writer.rs:127` 调用）。
- 公开文档确认：激活是否切换 Space 取决于系统设置
  "When switching to an application, switch to a Space with open windows"（默认开）。

### 关键的结构性发现：替身会在别的 Space 上被反复 order front

- 快照线程每 ~500ms 为每个受管窗口产出 `Ready` 帧；
  `ManagedStandIns::drain_events()`（`crates/spool-daemon/src/standin_host.rs:144-183`）
  在 **每个 tick**（`engine_host/reconcile.rs:59`）消费这些事件并对**所有已呈现替身**
  （包括属于其它 Space 的）调用 `presenter.present(...)`。
- `SystemStandInPresenter::present()` 结尾**无条件**
  `window.orderFrontRegardless()`（`system_standin.rs:262`）。
- `retain_managed_standins()`（`engine_host.rs:1956-1964`）用
  `all_managed_window_ids()`（**所有 Space 的树**）作为保留集合，
  所以其它 Space 的替身**始终保留在 `presented_rects` 里**，也始终会被重新 present。
- 结论：**用户在全屏 Space 时，属于 Space 1 的替身窗口仍每 500ms 被
  `orderFrontRegardless` 一次。** 这是 tick 驱动、无需用户命令的跨 Space 窗口操作。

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
  （`system_window_writer.rs:123-137`）。
- 该原语的调用点全部是命令或**指针命中替身**（`interaction.rs:104-112`）。
  指针路径用 `tree.find_leaf` 过滤，理论上当前 Space 的树为空时不会命中；
  但 `engine.current_space` 有两个可能失配的来源：
  1. 进入新 Space（尤其全屏 Space）后，事件批处理把 mouse-down 排在
     `SpaceChanged` 之前，或引擎主循环超时（日志记录 max loop 1506 ms、240 次 overrun），
     导致点击时引擎仍认为在旧 Space；
  2. `check_and_update_focus`（`engine_host.rs:1809-1829`）会把
     `engine.current_space` 改成 **AX 焦点窗口所在的 Space**，而不管系统当前可见 Space。
     在菜单点击令 AX 焦点短暂落到 Space 1 的窗口时，引擎的"当前树"会变成 Space 1。
- 一旦"当前树"变成 Space 1，下一次点击落在 Space 1 的替身矩形上就会
  `activate_window` → 系统切到 Space 1。这解释"sometimes"与"点击"。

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
  （`engine_host/interaction.rs:104-112`）里，且后者有 `tree.find_leaf` 过滤，当前 Space
  的树为空（全屏 Space）时不会命中。
- `set_application_hidden`（会 `unhide()`，有激活风险）：**无 production 调用方**。
