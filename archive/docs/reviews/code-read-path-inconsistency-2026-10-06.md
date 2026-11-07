# 代码审查：同一数据的多种读取路径（2026-10-06）

> 处理入口：18 项已按本地 tracker 约定登记为 wayfinding effort
> [同一数据的多条读取路径](../wayfinding/read-path-consistency/map.md)（`issues/01`–`18`），
> 逐票 `open → claimed → resolved`。本文是证据与分级来源，票据引用本文各节。

## 范围与方法

审查目标是「同一份数据存在多条读取/推导路径」这类不一致性，而不是功能缺陷或风格问题。
覆盖范围：显示与视口几何、窗口几何、焦点、工作区／Space、配置。

方法：先按领域并行扫描，再对每条候选逐一定位到源码核对行号与语义。下文所有行号均已本人复核。
判定分三档：

- **真重复**：同一事实有两个来源，彼此没有强制同步，可漂移。
- **部分有意**：分层本身合理，但边界处理或选用的矩形不统一。
- **有意分层**：平台边界／缓存／显式意图 vs 观测，属设计，非缺陷。

## 摘要

| 级别 | 编号 | 数据 | 两条读取路径 |
| --- | --- | --- | --- |
| 高 | D1 | 可用视口 | `actual_display_bounds` vs `checked_actual_display_bounds` |
| 高 | D2 | 显示器矩形 | `Display::bounds()`（含 menubar 偏移）被当作原始 CG 矩形用于命中/交集 |
| 高 | W1 | 窗口当前 frame | `Windows` 四个访问器 `frame`/`observed_frame`/`moving_frame`/`requested_frame` |
| 高 | W2 | 窗口几何真值 | `WindowOS.frame` 写穿缓存 vs `ObservedWindowFrame` |
| 高 | F1 | 选中 Tab | `FocusedMarker`/coordinator vs `tabs[0]` |
| 中 | W3 | 窗口所属显示器 | 面积重叠 vs 最近视口 vs strip 成员 vs strip 归属 |
| 中 | F2 | 焦点窗口 | confirmed（`Windows::focused`）vs requested（coordinator） |
| 中 | D3 | 菜单栏高度 | SLS+safeArea vs `frame − visibleFrame`+状态栏 |
| 中 | D4 | 几何是否过期 | `update_geometry` 逐字段比较 vs 有效几何含 override/notch |
| 中 | S1 | 活动工作区 | `ActiveWorkspaceMarker`（5 个写入者）vs `NativeTopology` |
| 中 | S2 | Space 控制可用性 | `SpaceControl::effective` vs inspection 的 config-only |
| 中 | C1 | 预设列宽回退 | 硬编码 `0.5`（三处）vs 默认首宽 `0.25` |
| 中 | C2 | 十六进制颜色 | `config::parse_hex_color` vs `bar::preferences::parse_hex_color` |
| 中 | C3 | 窗口规则解析 | `match_window_rules` vs `should_force_track_process` |
| 低 | F3 | 活动焦点窗口 id | 扫描布尔标志重导 vs 直接读 marker 实体 |
| 低 | D5 | NSScreen→display id | 同一映射四份拷贝 |
| 低 | C4 | 非活动窗口变暗 | 三个访问器各自重实现优先级链 |
| 低 | C5 | 边框圆角 Auto/10.0 | `Config::border_radius` vs `systems.rs` |

---

## 1. 显示与视口几何

### D1 [高] 可用视口有两份完整实现

「去掉菜单栏、边距、Dock 后的可用矩形」被算了两遍：

- `Display::actual_display_bounds` — `src/manager/display.rs:159-176`，未检查算术，`self.bounds()` 已含 `menubar_height()`，Dock 为负也照减。
- `Display::checked_actual_display_bounds` — `src/manager/display.rs:179-210`，用原始 `self.bounds` 字段再手动加 `menubar_height()`，全部 `checked_*`，Dock 为负直接返回 `None`。

两条路径各自被大量调用：前者经 `ActiveDisplay::actual_bounds`（`src/ecs/params.rs:121-123`）进入布局／滚动／鼠标／触发器；后者进入命令准入与 inspection（如 `src/inspection/spool.rs:163`）。**判定：真重复。** 同一份公式维护两次，且溢出与非法 Dock 行为不同——未来只改一处会导致「准入用视口」与「布局用视口」不一致。

### D2 [高] `Display::bounds()` 被当作原始 CG 矩形使用

`Display::bounds()`（`src/manager/display.rs:138-142`）在 `min.y` 上加了 `menubar_height()`，是「菜单栏以下」的语义。但同一个矩形被拿去和**未偏移的原始坐标**做比较：

- `src/commands/display_navigation.rs:43` 与 `:54`：显示器排序／方向排序用 `display.bounds()`。
- `src/commands/display_navigation.rs:96`：`display_at` 用 `display.bounds()` 对原始 CG 指针坐标做点包含。
- `src/ecs/state.rs:38`：`window_visibility` 用 `display.bounds()` 与窗口 frame 求交。
- `src/inspection/spool.rs:138`：`on_screen` 同样用 `display.bounds()` 求交。

窗口 frame（`ObservedWindowFrame`）与指针坐标来自 AX／CG 的绝对坐标，而 `bounds()` 的 y 原点已被下移。**判定：真重复（坐标系混用）。** 大小与 x 一致，`min.y` 相差该屏的菜单栏高度，顶部窗口的归属／可见性可能判错。

### D3 [中] 菜单栏高度两套来源与两套规则

- ECS：`SLSGetDisplayMenubarHeight`（`src/manager.rs:770-771`）存为 `Display.menubar_height`，再与 `safeAreaInsets().top` 得到的 notch 取 `max`（`src/manager/display.rs:144-148`，`src/ecs/display.rs:323-327`），**不裁剪**。
- Bar：`menu_height`（`src/bar/placement.rs:16-24`）用 `screen.y + screen.height - visible.y - visible.height` 与 safe_top 取大，再 `clamp(18.0, 64.0)`，回退用 `NSStatusBar` 厚度（`src/bar/appkit.rs:867-868`）。

**判定：真重复。** 同一物理量两个 API、两种组合顺序、一个裁剪一个不裁剪。

### D4 [中] 「几何是否过期」的字段集 ≠ 有效几何的字段集

- `update_geometry`（`src/manager/display.rs:116-122`）只比较 `bounds` 与 `menubar_height` 两个原始字段。
- 有效几何 `menubar_height()`（`:144-148`）还取决于 `menubar_height_override` 与 `notch_height`，而这两者不参与比较。

调用方据此判定 `Rejection::DisplayGeometryStale`（如 `src/commands/admission.rs:732-733`、`:827-828`）。**判定：真重复。** 当有效菜单栏高度经 override/notch 变化而原始字段未变时，会被判为「未过期」，准入可能基于与布局不同的视口。

### D5 [低] NSScreen ⇄ CGDirectDisplayID 映射有四份拷贝

同一段「读 `NSScreenNumber` 键转 `u32`」出现在：`src/util.rs:409-415`、`src/bar/appkit.rs:1199-1209`、`src/overlay.rs:632-643`、`src/platform/inspection/topology.rs:40-48`。**判定：真重复（拷贝）。** 当前语义相同，但重复的过滤／去重策略可能各自演化。

### D6 [低／有意分层] 显示全帧来自两个 native API

`CGDisplayBounds`（`src/manager.rs:769`，全局 Y-down）与 `NSScreen.frame()`（`src/bar/appkit.rs:865`、`src/overlay.rs:640`，Cocoa Y-up）都代表「同一块屏的全帧」，数值不可直接比较。**判定：部分有意**（Bar/overlay 自留在 Cocoa 空间），但说明「显示器矩形」在系统里没有唯一表示。

---

## 2. 窗口几何

### W1 [高] `Windows` 有四个 frame 访问器

`src/ecs/params.rs`：

- `observed_frame`（`:481-484`）——只读物理观测。
- `frame`（`:487-497`）——`observed → presented → Position+Bounds` 的兜底链，注释自称「非物理事实」。
- `moving_frame`（`:499-511`）——优先 `DesiredWindowFrame`，否则 `Position+Bounds`，再叠加 `RepositionMarker`/`ResizeMarker`。
- `requested_frame`（`:514-520`）——`Position+Bounds` + marker，忽略 `Desired`。

**判定：真重复。** 四个都回答「这个窗口的 frame 是什么」，`moving_frame` 与 `requested_frame` 仅在 `Desired` 优先级上不同。调用方按各自习惯选择（如 `focus.rs:838`、`scroll.rs:82` 用 moving；`transfer.rs:58`、`targeted.rs:98` 用 requested；`commands.rs:318` 用 frame），改一处语义不会同步到其他调用点。

### W2 [高] `WindowOS.frame` 写穿缓存与 `ObservedWindowFrame` 并存

- `WindowOS.frame` 字段（`src/manager/windows.rs:377`，访问器 `:1243-1245`）由 setter **乐观写入**：`set_ax_position`（`:989-991`）按请求值改 `min/max`，`set_ax_size`（`:1018`）改 `max`，不回读。
- `ObservedWindowFrame`（`src/ecs.rs:501-508`）是 ECS 侧物理投影，由 AX 读回写入。
- 命中测试读的是缓存：`src/ecs/mouse.rs:141,145`（`focused.frame().contains(pointer)`）、`:398`；另见 `handover.rs:474`、`triggers.rs:2108`、`commands.rs:984`。
- overlay／inspection 读的是观测：`src/ecs/systems.rs:1273`、`src/inspection/spool.rs:129`。

**判定：真重复（已知）。** 任何乐观写入或外部移动后，缓存可停在「目标 frame」，而物理观测是另一个值；同一窗口的命中判定与诊断输出因此可能不同。

### W3 [中] 窗口所属显示器有四种判定

- `src/ecs/state.rs:29-45`：最大**面积**重叠。
- `src/ecs/exit_restore.rs:70-89`：最大重叠，再按平方间距、id 兜底。
- `src/ecs/focus.rs:838-843`：由**包含该窗口的 strip** 反推屏（成员关系，不看 frame）。
- `src/inspection/spool.rs:130-134`：`display_id` 取 strip 归属，`on_screen` 却取 frame 面积——同一行 JSON 里两个来源。

**判定：真重复。** 跨屏或停在屏外的窗口会得到不同归属；inspection 甚至可能报出「frame 与 display_id 不相交」的记录。

---

## 3. 焦点

### F1 [高] 选中 Tab 被记了两遍

- 权威：`FocusedMarker`／`FocusCoordinator` 快照。
- 派生存列顺序：确认焦点时 `strip.edit_column(index, |c| c.move_to_front(entity))`（`src/ecs/triggers.rs:505-511`），把焦点成员换到 `tabs[0]`（`src/ecs/layout.rs:502-519`）；`move_to_front` 的注释还写着「the focused tab is tracked by `FocusedMarker`」。
- 读取规则各不相同：
  - `Column::top()`（`src/ecs/layout.rs:460-466`）与 `Column::at_or_last`（`:480-488`）：无条件 `tabs.first()`。
  - `LayoutStrip::is_inactive_tab`（`:1582-1585`）：`tabs.first() != entity`。
  - `focus/stacking.rs::selected_tab`（`:241-245`）：`tabs.contains(focus)` 否则 `first`。
  - Bar `selected`（`src/bar/state.rs:124-130`）与 state 文档 `projected.selected`（`src/ecs/state.rs:268-272`）：`column.top()`。

**判定：真重复。** 若 marker 变化而 `move_to_front` 未运行（coordinator 投影、恢复、未确认的 request），`tabs[0]` 与 marker 会各指一个 Tab，而上面五处读取器给出三种答案。

### F2 [中] confirmed 与 requested 焦点混用

- `Windows::focused()`（`src/ecs/params.rs:449-451`）只读 confirmed（且排除 `WindowUnavailable`），注释要求「读焦点只走这里」。
- coordinator 暴露 `requested_entity()` / `requested_in_space()`（`src/ecs/focus.rs`），多个系统直接用（`stacking.rs:223`、`systems.rs:1378-1389`、`reconcile.rs:1249`、`transfer.rs:108`）。
- 命令层不一致：`column_width.rs:124-131` 只用 confirmed；`layout_edit.rs:58-64` 与 `admission.rs:200-201,624-632` 用 requested-or-confirmed。

**判定：真重复。** 焦点切换在途时，「均衡列宽」作用于旧列，而其他布局编辑作用于新窗口。

### F3 [低] 活动焦点窗口 id 靠扫描重导

`src/ecs/state.rs:401-407` 在活动 Space 的 `row_windows` 中以 `find(|w| w.focused)` 反推 `active.focused_window_id`，而不是直接采用已知的 `focused_entity`（`:366`）。若焦点窗口被过滤或不在该行集合内，文档会给出 `None`，与全局 confirmed 焦点不一致。**判定：真重复（脆弱推导）。**

---

## 4. 工作区／Space

### S1 [中] `ActiveWorkspaceMarker` 有五个写入者

写入点：`src/ecs.rs:873`、`src/ecs/triggers.rs:527`、`src/ecs/focus.rs:919`、`src/ecs/native_space.rs:1603`、`src/ecs/workspace.rs:1004`。其中 `focus.rs`/`triggers.rs` 仅凭「该 strip 含有焦点窗口」就打标记，不要求它是当前可见 Space。

另一套权威是 `NativeTopology` 的可见性推导：`src/ecs/topology.rs:257-267`、`src/ecs/state.rs:78-84`。消费方混用两者，例如 state 文档同时产出 `space.focused`（marker）与 `space.visible`（topology）（`src/ecs/state.rs:460-461`）。**判定：真重复。** 单元标记被五处共享修改，却没有单一所有者维护「活动工作区 == 活动屏上可见 Space」的不变式。

### S2 [中] Space 控制可用性三处读取，报告的答案与生效答案不同

- 生效答案（config ∧ native capability）：`src/ecs/native_space.rs:527-539`，并发布到 state 快照 `src/ecs/state.rs:471-479`。
- inspection 只发布 config-only 布尔：`src/inspection/spool.rs:342`（`state.config.space_control_enabled()`）。
- 另有两处直接以 config-only 作为门槛：`src/ecs/native_space.rs:1251`、`:1464`。

`native_space.rs:520-521` 的注释声称「inspection 报告与门槛不会再分歧」，但 inspection 并未使用 `effective`。**判定：真重复。** 报告可能显示「已启用」，而实际所有操作因 native 能力缺失而成为空操作。

---

## 5. 配置

### C1 [中] 预设列宽的空列表回退硬编码 `0.5`，而默认首宽是 `0.25`

默认值 `default_preset_column_widths()` 首项是 `0.25`（`src/config.rs:764-766`），但空列表的三处回退都写成 `0.5`：

- `src/ecs/layout.rs:291-297`
- `src/commands/column_width.rs:155-157`
- `src/commands.rs:835-836`

**判定：真重复。** 用户若设 `preset_column_widths = {}`，得到的是未在任何地方定义的 `0.5`，与默认行为不同。

### C2 [中] 两个 `parse_hex_color` 行为不同

- `src/config.rs:573-586`：仅接受 6 位，任何错误回退为白色 `(1,1,1)`。
- `src/bar/preferences.rs:192-208`：接受 6 或 8 位（含 alpha），错误返回 `None`。

**判定：真重复。** 同一个 `#RRGGBBAA` 字符串对 Bar 合法、对窗口边框被静默当作白色。

### C3 [中] 窗口规则解析两套

- 通用解析 `Config::match_window_rules`（`src/config.rs:206-247`）：按 priority/name 排序，匹配 title 正则、bundle、role、subrole，并维护 `pending`（元数据未知时延迟）。
- `Config::should_force_track_process`（`src/config.rs:249-269`）：只按 `bundle_id` 精确相等且 `track == Some(true)`，忽略 priority/title/role/subrole 与 pending。

**判定：真重复。** 一条按 title/role 匹配的 force-track 规则不会生效，而同样条件的其他规则会生效。

### C4 [低] 非活动窗口变暗三个访问器各自重实现优先级链

`dim_inactive_opacity`（`src/config.rs:328-349`）、`dim_inactive_color`（`:351-361`）、`window_dim_ratio`（`:470-499`）分别展开同一段 `decorations.inactive.dim.*` → `options.dim_inactive_*` 的优先级链；`window_dim_ratio` 还用「是否配置了 color」来判断「这不是比例变暗」。**判定：真重复。** overlay 与 native 变暗可能给出不同答案。

### C5 [低] 边框圆角 `Auto`/`10.0` 在两处

`Config::border_radius`（`src/config.rs:413-428`）已把非 macOS 26 的 `Auto` 转成 `Value(10.0)`；`src/ecs/systems.rs:1518-1521` 又重写 `Auto` 分支并对 macOS 26 的 `Auto` 回退到同一个魔数 `10.0`。**判定：真重复（常量与语义）。**

---

## 6. 建议方向（不含实现）

按「先消除可导致行为分歧的，再收拢重复」排序：

1. **D1／D2**：给「可用视口」和「原始显示器矩形」各定一个唯一入口，其余调用点只接受该入口。D2 需先决定「屏幕矩形」到底指全帧还是菜单栏以下，再统一。
2. **W1／W2**：为 `Windows` 的 frame 读取收敛到一个带语义名的入口（物理／目标／请求），删掉兜底链；把命中测试与诊断从写穿缓存切到观测投影。
3. **F1**：让「选中 Tab」只有一个权威（建议 marker／coordinator），`Column::top`／`is_inactive_tab`／`selected_tab` 统一派生自它，避免依赖 `tabs[0]` 的隐式约定。
4. **F2**：为命令层选定「confirmed 还是 requested」的统一口径，并让 `column_width` 与其他布局编辑一致。
5. **C1／C2／C3**：把回退常量、颜色解析、窗口规则解析各收敛到单一定义，其余调用点引用。
6. **S1／D4／S2**：为 `ActiveWorkspaceMarker`、几何过期判定、Space 可用性分别指定唯一所有者，其余读取改为派生。

以上为审查发现，未改动任何代码。若需要，我可以按其中的某一项起草修复方案或回归测试。
