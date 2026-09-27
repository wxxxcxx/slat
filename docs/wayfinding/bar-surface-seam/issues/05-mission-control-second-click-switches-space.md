# Bar 的 Mission Control 图标连点两次会切到第二个 Space

Id: 05
Type: task
Label: wayfinder:task
Status: open
Assignee: none
Parent: [ADR 0008 — Bar surface seam](../../../adr/0008-bar-surface-seam.md)
Blocked by: none

## Question

用户 2026-09-27 报告：**间隔一定时间点击 Bar 上的 Mission Control 图标两次**，会定位（切换）到第二个 Space 上。注意是**两次独立点击、中间有间隔**，不是双击——所以任何「双击」相关的猜测都不是本票的成因方向。

具体后果：用户想要的应该是「打开概览」或「再点一次关掉概览」，得到的是**切换 Space**，即一次未经请求的 `FocusSpace`。这会移动桌面、改变键盘焦点所在的空间，属于用户没有下达的状态变更。

## 现状

**未复现。** 本票记录的是用户报告 + 待验证的成因假设，真机复现与定位在下一个会话进行。

## 已知的代码事实（读代码可得，非实测）

- MC 按钮是**真的 AppKit 控件**，不走 `Bar::press_at` 那条命中测试：`make_button`（`src/bar/appkit.rs:165`）用 `NSButton::buttonWithImage_target_action` 建按钮，target 是 BarView，action 是 `sel!(openMissionControl:)`。
- 点击它 → `open_mission_control`（`src/bar/appkit.rs:88-90`）→ `self.enqueue(Action::MissionControl)`。
- `Action::MissionControl` 由 `src/commands.rs:193` 处理，调用 `manager.perform_system_overview(overview)`——即**由 Spool 主动请求系统概览**，不是被动观察。
- 反过来说，`Action::FocusSpace { space_id }` 才是「切 Space」，它走的是 `Bar::press_at` 的 `space_at(...)`（`src/bar/runtime.rs:436-438`），与 MC 按钮是两条不同的路。
- Bar 面板的可交互性由**悬停**决定：`surface.set_interactive(display_id, self.hovered)`（`src/bar/runtime.rs:585`），而 `set_interactive` 直接切 `setIgnoresMouseEvents`（`src/bar/appkit.rs:811-813`）。

## 待验证的假设（按优先级，都可证伪）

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

## 来源

- 用户报告，2026-09-27（本仓会话）。
