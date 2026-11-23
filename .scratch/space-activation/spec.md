# Spool 激活与 Space 边界规格（窄化激活、方向导航不跨 Space、可见 Space 不变式）

## 问题陈述

用户报告：在其他 Space（非第一个 Space）的**全屏窗口**里操作时（例如点菜单），
有时会自动跳回**第一个 Space**。

根因已定位（完整证据见
[`.scratch/spool-space/space-jump-investigation.md`](../spool-space/space-jump-investigation.md)）：

> Spool 交焦点用的是 `NSRunningApplication.activate(.ActivateAllWindows)`
> （`crates/spool-platform/src/appkit.rs:97-101`，由
> `crates/spool-platform/src/system_window_writer.rs:116` 调用）。这个方法会让 macOS
> **切到被激活 App 的窗口所在的 Space**。而 Spool 的受管窗口**全部在第一个 Space**，
> 所以只要 Spool 在任何别的 Space（尤其全屏 Space）里执行一次激活，用户就被拉回第一个 Space。

三条决定性证据（出处同上）：

1. `spool tree` 实时输出显示唯一有受管窗口的 Space 是 `#1`；`#3761`/`#3765`/`#3794`
   的树为空。→ 激活目标必然在 `#1`，这解释了"为什么总是第一个 Space"。
2. daemon 日志里 54 次跳到 Space 1 几乎都伴随 `ApplicationActivated`；
   `SLSManagedDisplaySetCurrentSpace` 从未被调用。→ 是**激活**触发的系统切 Space，
   不是 Spool 显式切换。
3. Spool 窗口的 `AppVisible`/`AppDrawing` assertion 密集出现在跳转**之后**
   +0.05~0.16 s。→ "窗口 order front 把 WindowServer 拉回去"被因果方向推翻。

触发路径有两条：

- **A 命令路径**：Focus 命令在焦点实际变化、或显式切层（`FocusCommand::Floating` /
  `Tiling`）时走 `activate_window`；ToggleFloating 切换层级时同样会激活
  （`crates/spool-daemon/src/engine_host.rs:446-466`、`:424-442`、`:2794-2798`），
  入口包括状态栏菜单（`Sources/SpoolAppCore/AppDelegate.swift:757-794`）、CLI 与热键。
  注意：菜单点 Focus 但焦点没有变化时**未必**激活——这与"52/54 次跳转前后没有热键
  记录"的解释有关。
- **B 指针路径**：全局 mouse-down → `begin_pointer_interaction`
  （`crates/spool-daemon/src/engine_host/interaction.rs:110-146`）→
  `standins.stand_in_at(point)` 命中替身 → `activate_window`（`:141-145`）。
  **命中没有任何 Space 守卫**：`stand_in_at` 按所有 Space 的 `presented_rects` 命中，
  任意坐标落在任意 Space 的替身矩形上都会无条件激活；引擎 adopt 滞后只是加重条件。

## 已定决策（owner 拍板；第 3 条的成因描述已按 main 语义校正）

1. **方向导航永不切换 Space；只有显式指定目标的命令才切换。**（2026-11-23 owner 修订，
   原文：*「方向导航不应该切换不同的 space，方向导航应该找不到窗口，不切换是正确的行为。
   只有明确指定 id 才切换。」*）方向导航（`focus left/right/up/down/first/last/next/prev`、
   `focus tiling/floating`、display focus 的链内解析等）只在自身可见 Space 链内解析；
   找不到目标就是 no-op，不调用 `switch_space`，也不激活别的 Space 的窗口。
   `space switch <id>`、`space move <space> --follow` 这类用户点名 Space/目标的命令
   仍走既有 `switch_space_target` / follow 路径显式切换。这推翻了本规格初版
   「跨 Space 的 focus 命令显式切过去」的决策。
2. **`check_and_update_focus`：忽略位于不可见 Space 的 AX 焦点。**
   `engine.current_space` 保持不变，只记一条诊断；不得把当前树切到任何显示器上不可见的 Space。
3. **不做「全屏硬跳过」这条独立特判。** 理由（owner 已确认理解）：替身绑定在 Space #1，
   不会在全屏 Space 上显示，所以不存在「全屏 + 替身同时可见」。路径 B 的成因是
   **替身命中缺少 Space 守卫**（`stand_in_at` 按所有 Space 的 `presented_rects` 命中，
   命中即激活）；引擎 adopt 滞后只是加重条件，不是成因。修法 2（实时
   `spaces_of_window` + 可见 Space 判据）已堵死；再补的兜底是「**实时 Space 读取失败
   或为空时一律不激活**」，而不是特判全屏。若将来真需要全屏特判，另开票。
   *（2026-11-23 按 main 语义校正了成因描述，决策内容不变。）*

## 解决方案

引入一条不变量，四项修法都是它的推论：

**Activation Space Invariant（激活 Space 不变式）：**
Spool 只在目标窗口属于某个 **Visible Space** 时才对该窗口发起
**Window Activation**；目标不在 Visible Space 时，任何激活路径都不激活、不切换
（方向导航视为「找不到窗口」），只记一条诊断。实时 Space 读取失败或为空时，一律不激活。
Space 切换只能来自显式指定目标的命令（`space switch`、`space move --follow`），
它们走既有的 `switch_space_target` / follow 路径，不经过激活守卫。

配套：激活只影响**目标窗口**，不再请求把同一 App 的其他窗口一起抬到前台。

## 用户故事

1. 作为一个在其他 Space 用 Spool 方向焦点命令的用户，我想要 Spool 把目标当作找不到、
   不切换我的 Space，以便方向键只在我看得见的 Space 里移动焦点。
   只有我明确点名 Space/目标的命令才允许切换。
2. 作为一个在全屏 Space 里点击的用户，我想要点击不会把我弹回第一个 Space，以便操作不被打断。
3. 作为一个 AX 焦点短暂落在不可见 Space 窗口上的用户，我想要引擎的当前树保持不变，
   以便气泡与分割把手不会跑到看不见的 Space 上。
4. 作为一个激活某个窗口的用户，我想要同一 App 的其他窗口不被一起抬到前台，
   以便激活一个窗口不会顺带改变别的 Space 的层序。

## 实现决策

### §1 激活 Space 不变式

- 每次 Window Activation 之前，必须确认目标窗口的实时 Space 归属（
  `DesktopReading::spaces_of_window`）包含一个 **Visible Space**。
- Visible Space 的判据沿用 `GLOSSARY.md` 与 `EngineHost::visible_spaces()`：
  某块显示器当前显示的 Space。多显示器时按**指针/目标所在的那块显示器**解析；
  指针不在任何显示器内时退回 `active_space()`。
- `Ok(Some(list))` 且 `list` 含该 Visible Space → 允许激活。
- `Err`、`Ok(None)`、`Ok(Some(空))` → **不激活**，只记诊断。
- 目标窗口不属于任何 Visible Space → **不激活、不切换**，只记诊断；
  方向导航把它当作「找不到窗口」（no-op）。
- 激活原语本身（`WindowWriting` / `SystemWindowWriter`）不感知 Space；
  不变式由 `EngineHost` 在调用前保证。

### §2 命令路径：方向导航不跨 Space

- 适用：`EngineCommandResult::Focused`、`EngineCommandResult::ToggledFloating`，
  以及任何以"把焦点交给某窗口"为目的、但没有点名具体目标的命令结果。
- 方向导航（`focus left/right/up/down/first/last/next/prev`、`focus tiling/floating`、
  display focus 的链内解析等）只在当前可见 Space 链内解析。
  目标窗口**在** Visible Space → 照常激活（行为与今天一致）。
- 目标窗口**不在** Visible Space → **不激活、不调用 `switch_space`**，记一条诊断；
  对用户就是"这个方向没有窗口"。
- 只有显式指定目标的命令可以切换 Space：
  `space switch <id|next|prev>`（`switch_space_target`）与
  `space move <space> --follow`（follow 路径，见 `engine_host.rs` 的容器迁移）。
  它们本来就以"切换 Space"为目的，沿用既有 2s 确认序列，不受本守卫影响。
- 已经由 `switch_space_target` / 容器跨屏 follow 确认切换后的激活
  （`try_activate_focused_container`、容器 follow）视为已满足不变式，
  不重复切换；但若目标窗口的实时 Space 仍不可读或与确认值不符，则不激活。

### §3 指针路径：实时归属，失败即不激活

- 现状：`begin_pointer_interaction` 在 `standins.stand_in_at(point)` 命中替身后
  **没有任何 Space 校验**就 `activate_window`（`interaction.rs:141-145`）；
  `stand_in_at` 按所有 Space 的 `presented_rects` 命中。旧版本的 `tree.find_leaf`
  守卫在 main 上已不存在。
- 必须补上判据：该替身窗口的 `spaces_of_window` 必须包含**指针所在显示器**的
  `current_space`（该显示器读不到时退回 `active_space()`）。
- 不满足、读取失败或为空 → 该次 mouse-down **不把该替身当作交互源**：不激活、
  不发起任何 Spool 指针交互。该 handler 只负责 slot drag、split handle 与替身点击；
  普通窗口拖动由 macOS 原生处理，不存在真实窗口回退分支。
- 不做显式切 Space（决策 3）：指针点击是对**当前可见内容**的操作，
  跨 Space 的替身不该被点中。
- 开销：`begin_pointer_interaction` 已经为 `current_split_handle_placements()` 读过一次
  `displays()`；本规则复用这次读取，只新增一次 `spaces_of_window`
  （Space 隔离规格实测约 0.05ms 量级）。每次 mouse-down 一次，不进入 tick 路径。

### §4 焦点采纳：只接受可见 Space

- `check_and_update_focus`（`crates/spool-daemon/src/engine_host.rs:2742-2772`）
  在设置 `engine.current_space` 之前，必须确认目标 Space 属于本趟
  `sync_visible_spaces` 的可见集合。
- 不可见 → 不切换 `engine.current_space`、不改当前树、不移动气泡与把手；
  只记一条诊断。
- 可见 → 行为与今天一致（含 `focus_display_id` 更新）。
- 诊断去重：同一 `(focused_space, current_space)` 组合只记一次，
  不得每 tick 刷一条。

### §5 窄化激活

- `crates/spool-platform/src/appkit.rs:97-101` 的 `activate_application` 去掉
  `.ActivateAllWindows`，改为空 options。
- 探针专用的 `activate_application_for_probe`（`appkit.rs:77-81`）**一并**改为空 options：
  它运行在用户真实桌面上，`ActivateAllWindows` 同样能造成跨 Space 抬升；
  现有探针只断言 `application_is_active` 或 `focused_window`，不依赖"抬升所有窗口"。
- `SystemWindowWriter::activate` 仍然是
  `NSRunningApplication.activate` → `AXRaise` → `AXMain=true` → `AXFocused=true`，
  目标窗口的聚焦语义不变。

### §6 诊断

- 新增诊断只用于"因 Space 边界而放弃激活/切换"，沿用 `com.spool` 的 `engine`
  category 与既有 `report_state_transition` / `report_error` 形态。
- 不得在成功路径新增每 tick 日志。

## 验收标准

- §1：四个 daemon 激活点（`engine_host.rs:1231`、`:1455`、`:2788`、`:2795`）
  在目标 Space 不可读/不可见时都不调用 `WindowWriting::activate`。
- §2：目标窗口不在 Visible Space 时，方向导航不调用 `SpaceSwitching::switch_space`、
  不激活，只记一条诊断；只有显式指定目标的 `space switch` / `space move --follow`
  仍会切换。
- §3：替身属于不可见 Space 时，同一坐标的 mouse-down 不产生激活、不产生替身拖拽；
  Space 读取失败同样不激活。
- §4：AX 焦点窗口属于不可见 Space 时，`engine.current_space()` 与本趟可见集合保持一致；
  诊断至多一条。
- §5：production 与 probe 的激活选项都不含 `ActivateAllWindows`；
  `writer.activate` 仍执行 `AXRaise`/`AXMain`/`AXFocused`。
- 既有行为不回退：目标窗口本来就在 Visible Space 时，激活结果与今天一致。

## 不做什么（四项修法共同）

- **不**读 live frame 来决定激活（Space 归属用 `spaces_of_window`，不是坐标）。
- **不**改任何窗口的 `collectionBehavior` / level / `orderFront*`。
- **不**新增定时器、轮询或后台线程。
- **不**做"全屏硬跳过"特判（决策 3）。
- **不**改容器树布局、ratio、swap/move 语义。
- **不**改 `SpaceSwitching` 的 `switch_space` 实现；只用它。
- **不**把 Space 判据下沉到 `spool-platform` 的 writer；writer 保持 Space 无关。

## 测试决策

**什么算好测试。** 只测可观察行为，停在既有 seam 上：

| seam | 类型 | 现有测试套件/位置 |
| --- | --- | --- |
| `begin_pointer_interaction` + `TestStandIns` + `TestDesktop` | host 行为 | `crates/spool-daemon/src/engine_host/tests.rs` |
| `check_and_update_focus`（经 `sync_windows`） | host 行为 | 同上 |
| 命令结果激活（`execute` + `TestWriter::activated`） | host 行为 | 同上 |
| 激活选项 | 纯值断言 | `spool-platform` 单测（新增纯函数 seam） |

必须守住的断言：

- §1/§3：替身窗口的 `spaces` 只含 Space 8，`world.space`（可见）为 7，
  mouse-down 命中该替身矩形 → `TestWorld::activated` 为空，且没有替身拖拽。
- §1/§3：`fail_spaces_for = Some(standin)` → 同样不激活。
- §3：替身与可见 Space 一致 → 激活，且只有一个目标窗口。
- §2：目标窗口 `spaces` 为 `[8]`、可见为 `[7]`、`displays()` 列出 Space 8 →
  方向导航不激活、`space_switch_requests` 为空、有一条诊断；
  反向验证：把守卫改回「切换+激活」，该用例必须变红。
  显式 `space switch` 路径由既有 `switch_space_target` 测试覆盖。
- §4：`focused_window` 属于 Space 8、可见集合为 `[7]` → `engine.current_space()` 仍为 7。
- §5：激活选项不包含 `ActivateAllWindows`（production 与 probe 两个入口）。

**不测什么。** 不驱动真实窗口、不依赖真实 Space、不测 macOS 的隐式激活行为本身。

## 真机验证

确定性测试无法证明"用户不再被弹走"——那需要真实的多 Space 桌面。
真机验证单独成票（`issues/05-real-machine-verification.md`），记账方式：

- `Requires: macos-27, accessibility, active_multi_space`
  （需要 Space 1 有受管窗口、另一个 Space 跑一个 App；
  有原生全屏 Space 更接近用户报告，但 `active_multi_space` 是硬前提）。
- 缺少 profile 时结果是 `BLOCKED`，不得写成 `PASS`。
- 执行等级 `human-required`：需要人手动点菜单/按 Spool 焦点键并观察是否跳 Space。
- 证据写入 `.scratch/space-activation/evidence.json`，Markdown 只做人类可读摘要。

## 不在范围内

- 跨屏 / 跨 Space 的主动窗口迁移（已有 `.scratch/cross-display-migration/`）。
- 全屏 Space 的其它特判。
- 替身窗口的 collection behavior 与视觉。
- `activate` 的异步完成语义（`switch_space` 已做 2s 确认；不新增等待策略）。

## 补充说明

- 本规格描述**待实现**的行为；根因、日志证据与被推翻的备选假设见
  [`.scratch/spool-space/space-jump-investigation.md`](../spool-space/space-jump-investigation.md)。
- 架构裁决见 [ADR-0026](../../docs/adr/0026-activation-never-implies-a-space-switch.md)。
- `GLOSSARY.md` 的 **Window Activation** 条目已随 2026-11-23 owner 修订同步：
  方向导航不跨 Space，只有显式指定目标的命令可以切换。
