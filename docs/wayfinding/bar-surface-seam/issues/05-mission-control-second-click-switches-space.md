# Bar 的 Mission Control 图标连点两次会切到第二个 Space

Id: 05
Type: task
Label: wayfinder:task
Status: resolved
Assignee: none
Parent: [ADR 0008 — Bar surface seam](../../../adr/0008-bar-surface-seam.md)
Blocked by: none

## Question

用户 2026-09-27 报告：**间隔一定时间点击 Bar 上的 Mission Control 图标两次**，会定位（切换）到第二个 Space 上。注意是**两次独立点击、中间有间隔**，不是双击——所以任何「双击」相关的猜测都不是本票的成因方向。

具体后果：用户想要的应该是「打开概览」或「再点一次关掉概览」，得到的是**切换 Space**，即一次未经请求的 `FocusSpace`。这会移动桌面、改变键盘焦点所在的空间，属于用户没有下达的状态变更。

## 现状

**已复现，成因是假设 1。** 真机判别结论：概览打开后，第二次点击被 Spool 的全局事件 tap **看到了**（`event tap mouse down point=(882.0, 14.5)`），但既没有触发 `openMissionControl:`，也没有触发 `BarView mouseDown:`——它**根本没到 BarView**。原因是 Mission Control 自己的 Space 缩略条在概览期间占满了整条菜单栏带。本机 3 个 Space 时缩略图宽 160pt 居中，「Desktop 2」占 x 880–1040，正好盖住 MC 图标（AX 边界 x 869–895），于是那次点击落在缩略条上、切换到了第 2 个 Space。

对照实验（同一台机器）：

- **CLI 差分**：连发两次 `spool session mission-control`（间隔约 2s）→ 概览开、再关，**没有切 Space，零 `FocusSpace`**。说明意图路径干净，问题只在点击的物理落点。
- **消除实验**：概览打开时，在带的 x=300 处点击 → **退出**概览（Mission Control 自己处理）；在 MC 图标处（逻辑 882,14.5）点击 → 激活第 2 个 Space。坐实缩略条拥有整条带。
- **三次独立点击**：均稳定复现（切到 Space id 118，即第 2 个）。

修复见下「结论与修复」。

## 已知的代码事实（读代码可得，非实测）

- MC 按钮是**真的 AppKit 控件**，不走 `Bar::press_at` 那条命中测试：`make_button`（`src/bar/appkit.rs:165`）用 `NSButton::buttonWithImage_target_action` 建按钮，target 是 BarView，action 是 `sel!(openMissionControl:)`。
- 点击它 → `open_mission_control`（`src/bar/appkit.rs:88-90`）→ `self.enqueue(Action::MissionControl)`。
- `Action::MissionControl` 由 `src/commands.rs:193` 处理，调用 `manager.perform_system_overview(overview)`——即**由 Spool 主动请求系统概览**，不是被动观察。
- 反过来说，`Action::FocusSpace { space_id }` 才是「切 Space」，它走的是 `Bar::press_at` 的 `space_at(...)`（`src/bar/runtime.rs:436-438`），与 MC 按钮是两条不同的路。
- Bar 面板的可交互性由**悬停**决定：`surface.set_interactive(display_id, self.hovered)`（`src/bar/runtime.rs:585`），而 `set_interactive` 直接切 `setIgnoresMouseEvents`（`src/bar/appkit.rs:811-813`）。

## 待验证的假设（按优先级，都可证伪）

**结论：假设 1 成立，2、3 被证伪。**

1. ✅ **成立。** 概览打开后，第二次点击没有落到 Spool 的按钮上，而是落到了 Mission Control 自己的 Space 缩略条上。
   - 实测：`mouseDown:` 未被调用；`openMissionControl:` 未被调用；点击被缩略条消费并切换到第 2 个 Space。
2. ❌ 证伪。`Bar::press_at` 未被调用，也没有返回 `FocusSpace`；没有任何 Bar 来源的 `FocusSpace`。
3. ❌ 证伪。日志里没有第二次 `perform_system_overview`；切换 Space 由 Mission Control 自身完成，不是 Spool 派发。

（原文保留如下，供追溯）

1. **概览打开后，第二次点击没有落到 Spool 的按钮上，而是落到了 Mission Control 自己的 Space 缩略条上。**
   - 预测：MC 打开时把指针停在 MC 图标处再点一次，命中目标不是 Spool 的 BarView（`mouseDown:` 不被调用），而 Space 会切到第 2 个。
   - 若成立，修的方向是**让第二次点击要么被 Spool 消费掉、要么根本不发生在那个位置**，而不是猜 Space 编号。
2. **Bar 面板在概览期间仍在上层，Spool 收到了第二次点击，但它被解释成了对某个 Space 槽的点击**（例如 `press_at` 用的布局在概览期间已经过期，或按钮悬停高亮改变了命中区域）。
   - 预测：`press_at` 在第二次点击时返回 `Some(Action::FocusSpace { .. })`，且 `space_id` 是第 2 个 Space。
3. **两个 `Action::MissionControl` 语义不对称**：第一次开、第二次不是「关」而是重新开一次概览，概览自身的 Space 条随后响应了某次延迟点击。
   - 预测：日志里出现两次 `perform_system_overview`，且两次都成功；随后有一次 `FocusSpace` 不是 Bar 派发的。

**假设 1 与 2 的区别是可观测的**：假设 1 下 Spool 的 `mouseDown:` 不会被调用（点击根本没到 BarView）；假设 2 下会被调用并返回 `FocusSpace`。这决定修哪一侧，所以复现时**必须先测这一点**。

## 复现与取证计划（真机）

桌面三个 Space（本机实测）：id 1（Bar 第 1 个，user，可见）、id 3（Bar 第 2 个，user，隐藏）、id 16（Bar 第 3 个，fullscreen，隐藏）。**报告说切到「第二个 Space」，对应 id 3**——注意 id 与 Bar 位置不是一回事，记录时两个都要写。

> 事后注：诊断中的点击破坏了 id 3，重建后它变成 id 118（同序号）。当前权威拓扑见文末「关于桌面 Space 的说明」。

1. 记录初始态：`spool space list --json`、`spool session inspect --source native --show active --json`（原生焦点）。
2. 在 Bar 上点一次 MC 图标，等概览稳定；记录 `space list` 与原生焦点。
3. 指针**不动**，间隔约 1–2 秒再点同一位置一次；记录同样两项。
4. 关键判别：第二次点击是否到达 Spool。要能分辨，需在 `mouse_down`（`src/bar/appkit.rs:108-115`）与 `Bar::press_at` 的返回处各加一条**带唯一前缀**的临时日志（例如 `[DEBUG-mc2]`），跑完即删。
5. 同时抓 `spool::focus_diagnostics` 与 `spool::ecs::workspace=debug`，确认是否有非 Bar 来源的 `FocusSpace`。
6. 用 `Action::MissionControl` 的处理路径（`src/commands.rs:193`）确认第二次点击是否再次触发 `perform_system_overview`。

## 边界

- 不先改代码再找原因：**先拿到可判别的证据**（第二次点击到没到 Spool），再决定修哪一侧。
- GUI 点击属外部副作用；操作前确认目标点，且只点 Bar 上那一个图标，不做其他桌面变更。
- 修复需附「在旧代码上失败」的判别证据；mock 能覆盖的部分（`press_at` 的命中测试、`Action` 派发）在 `src/bar/runtime.rs` 的既有测试里已有位置，但**「点击是否到达 BarView」只能真机判别**，mock 证明不了。
- 概览期间写几何是否安全另有其票（[runtime-state 02](../../runtime-state/issues/02-admission.md)），本票只管这个点击。

## 结论与修复

### 机制（实测）

Mission Control 打开时，它的 Space 缩略条占满整条菜单栏带。Bar 面板此时仍在原处，但**点击被缩略条拿走**：第二次点击既没进 `BarView mouseDown:`，也没进 `openMissionControl:`。

**修法：概览在时把 Bar 隐藏掉。**

Bar 画在概览自己的 Space 缩略条上，本身就是一个**假承诺**——用户看到能点的按钮，点下去却落到背后的缩略图上、切了 Space。隐藏它比抢那一下点击更诚实：屏幕不再显示一个用不了的东西。

- **用 `orderOut` 而不是淡出或改 alpha**：概览要整条带，透明的面板照样还在那里吃掉点击。
- **evaluated 每帧、幂等**：`PanelRecord` 记 `overview_hidden`，只在翻转时调原生；`AppKitSurface::ensure_panel` 每帧会重排面板，不记状态的话下一帧就把 Bar 又顶回概览之上。
- **任一显示器看到概览就全部隐藏**：概览是整个桌面的属性，不是某个显示器的。
- **`pointer_is_on_chrome` 跳过隐藏的面板**：别向 ECS 报告「指针在 Bar 上」。
- 顺带修掉一条真实的判据：`bar_projection_dirty` 加入 `MissionControlActive::is_changed()`，隐藏/恢复在该边界上就生效，不用等 1 秒心跳。

**此前试过、已否决的另一种修法（留档）**：由全局事件 tap 认领这次点击、替指针所在的按钮派发 action。它能工作，但要处理 down/up 配对、release 丢失、几何归属，还让一个可见按钮在概览期间"借"全局 tap 存活。用户选择隐藏 Bar，代码净减 68 行。

### 改动文件

- `src/bar/runtime.rs` —— `BarCapabilities.overview_active`、`ViewState.overview_active`、端口 `BarSurface::set_overview_hidden`、`Bar::overview_is_active`，以及 `RecordingSurface` 的测试记录。
- `src/bar/appkit.rs` —— `PanelRecord::overview_hidden` 与 `set_hidden`（`orderOut`/`orderFrontRegardless`）、`AppKitSurface::set_overview_hidden`、`ensure_panel` 不再重排隐藏面板、`pointer_is_on_chrome` 跳过隐藏面板。
- `src/bar/model.rs` —— `BarSnapshot.overview_active` 与 `with_overview`。
- `src/bar/mod.rs` —— `update_bar` 读取 `MissionControlActive` 并 `with_overview`。
- `src/ecs.rs` —— `bar_projection_dirty` 加入 `MissionControlActive::is_changed()`。
- `src/platform/input.rs` —— 移除已否决的认领机制（`OVERVIEW_CLICK`、`claimed_press`、`CLAIM_RELEASE_WINDOW`），回到原样。
- `docs/adr/0008-bar-surface-seam.md` —— 端口清单改名。

### 验证

- **单元测试（会红）**：`an_overview_hides_the_bar_instead_of_leaving_a_dead_toolbar`、`the_bar_comes_back_when_the_overview_closes`、`an_overview_on_any_display_hides_every_bar`。抽掉 `update` 里的发布后**三条全部失败**，恢复后通过。
- **真机**：概览打开时 `set_overview_hidden(true)` 每帧触发，Bar 面板从 1 个变 0 个；关闭后 `set_overview_hidden(false)`，面板回到 2 个（本机两块屏）。日志逐帧可见，两个方向都实测到。
- `cargo fmt --all`；`cargo test -p spool` → 1333 passed, 0 failed, 2 ignored；`cargo clippy -p spool --all-targets -- -D warnings` 干净。临时探针 `[DEBUG-hide]` 已删除。

### 关于桌面 Space 的说明（重要）

诊断期间的 GUI 点击**破坏过用户的第 3 个 Space**（权威来源 `com.apple.spaces.plist` 的 id 从 [1,3,16] 变为 [1,16]，Spool 记录 `Space destruction pending workspace_id=3`）。这是**诊断点击造成的，不是 Spool 的删除路径**——Spool 的 `CreateSpace`/`DeleteSpace` 原生意图在未启用 `experimental_space_control` 时根本未实现，本机该开关是关的。

已通过 Dock 的 AX `add desktop` 按钮（`group "Spaces Bar"` → `button desc="add desktop"`，`perform("AXPress")`）重建，前后两次。**重建的 Space 拿到新的 macOS id**：先 114、后 118，序号（ordinal 2）与用户可见位置一致。**原 id 3 不可恢复**——这是 macOS 的行为，不是 Spool 能回滚的。当前拓扑：id 1（可见）、id 118（ordinal 2）、id 16（fullscreen）。

## 来源

- 用户报告，2026-09-27（本仓会话）。
