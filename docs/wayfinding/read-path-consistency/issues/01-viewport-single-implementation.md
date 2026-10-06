# 可用视口收进单一实现

Id: 01
Type: task
Label: wayfinder:task
Status: resolved
Assignee: codex
Parent: [同一数据的多条读取路径](../map.md)
Blocked by: none

## Question

「去掉菜单栏、边距、Dock 后的可用矩形」被算了两遍，两份在溢出行为与非法 Dock 上答案不同。决定这个值由哪一个实现产出、另一条路径如何变成它的包装。

## 现状（只读核对，基线 `acc4d72`）

- 未检查版：`src/manager/display.rs:159-176` `actual_display_bounds`，用 `self.bounds()`（已含 `menubar_height()`），全部 `+=`/`-=`，负 Dock 照减。
- 检查版：`src/manager/display.rs:179-210` `checked_actual_display_bounds`，用原始 `self.bounds` 字段再手动加 `menubar_height()`，全部 `checked_*`，负 Dock 返回 `None`，并要求最终宽高为正。
- 消费方：布局／滚动／鼠标／触发器走未检查版（经 `ActiveDisplay::actual_bounds`，`src/ecs/params.rs:121-123`）；命令准入与 inspection 走检查版（如 `src/inspection/spool.rs:163`）。

## 复核结论（2026-10-06，7 模型聚焦复核）

Nemotron 3 Ultra / Muse Spark 1.3 / Big Pickle / Space Bunny / MiMo-V2.6-Flash / Ling 3.1 Flash / Fledge Alpha **七个会话全部确认本票成立**（各自只读，未改代码；`jev-1.13-free` 在目录中不存在，未参与）。三处措辞需修正：

1. **分流不是干净两分**：checked 版还进入 `src/ecs/exit_restore.rs:280`、`src/ecs/systems.rs:1854`、`src/ecs/native_space.rs:1491`，以及 `src/commands/column_width.rs:241`、`src/commands/layout_edit.rs:190`；「鼠标走未检查版」被 `native_space.rs:1491`（warp 走 checked）反驳。真实分界是「准入/校验侧 vs 应用/渲染侧」；未检查版 15 处里仅 2 处（`focus.rs:784`、`scroll.rs:317`）经 `ActiveDisplay::actual_bounds`，其余直调。
2. **主要分歧源是终宽高正性校验，而非负 Dock/溢出**：负 Dock 与溢出在生产不可达（`locate_dock` 保证 size≥1，`display.rs:124-136`）；但 `padding_*` 是**无 clamp 的 `u16`**，`padding.top=1200` 即让未检查版返回负高倒置矩形，已在 7 个无守卫调用点产生可见后果（`workspace.rs:1143` 把浮动窗口夹到屏下 452px、`mouse.rs:75` 死区恒真、`triggers.rs:1737` 负尺寸帧）。
3. **正性谓词有第三份拷贝**：`src/ecs/window_frame.rs:129-135 checked_frame_size` 与 checked 版终门 `display.rs:207-209` 逐字相同；且 `layout.rs:310/1751/1819/1889/2160`、`scroll.rs:176` 已是「`actual_display_bounds` + `checked_frame_size`」的组合。

另：`triggers.rs:1015/1737` 返回 `Option` 却恒为 `Some`（假可失败接口）。

收口方式的复核分歧：**Space Bunny 明确反对 `unwrap_or` 兜底**——`unwrap_or(self.bounds())` 会把准入的显式拒绝变成布局的隐式降级，违反本票边界；它建议让 `actual_display_bounds` 返回 `Option`、废弃 `checked_` 变体，并逐一为 6 个无守卫调用点定契约。多数其他复核建议「checked 为唯一实现 + `actual` 薄包装」，但未处理兜底语义。**该分歧待用户裁决**。

## 处理方向

不预设。候选：
1. 一个 `checked` 实现 + 一个 infallible 包装（非法时如何回退需决定）。
2. 单一 `Viewport` 值，计算一次并缓存。
3. 保留两入口，但让未检查版由检查版派生（`unwrap_or` 回退需定义）。

## 边界

- 不改视口语义（菜单栏 / 边距 / Dock 的组合顺序与优先级）。
- 不改各调用点「非法即拒绝」的既有判定。

## 验证契约

`cargo fmt --all --check`；两套 clippy `-D warnings`；`cargo test -p spool`。
新增测试需有鉴别力：断言两入口对同一 `Display` + `Config` + `Dock` 给出同一矩形（合法值），并对负 Dock 的既定行为固定；故意只改其中一个公式时测试应变红。

## Resolution

用户 2026-10-06 裁决**方案 C**：`checked_actual_display_bounds` 为唯一实现，`actual_display_bounds` 改为带显式 fallback 的包装。（7 模型复核中 Space Bunny 反对 `unwrap_or` 兜底；用户裁决采纳 C，并用「退化为菜单栏以下全帧」作为显式 fallback。）

**改动**（`src/manager/display.rs`）：

- `actual_display_bounds` 体改为 `self.checked_actual_display_bounds(dock, config).unwrap_or_else(|| self.bounds())`，并补文档说明契约：合法时等于 checked 值；不可表示时退化为菜单栏以下全帧（忽略边距与 Dock，但始终是合法矩形）。
- `checked_actual_display_bounds` 保留为**唯一**公式实现，补文档标明其为单一来源。
- 新增 4 条单元测试（`manager::display::tests`）：合法输入（None/Bottom/Left/Right/Hidden × padding）两入口一致；padding 压塌、负 Dock、`i32` 溢出三类非法输入下 checked 拒绝而 actual 退化为 `self.bounds()`。

**行为变更**：非法视口下 `actual_display_bounds` 不再返回倒置/回绕矩形，而是退化为菜单栏以下全帧。此前 7 个无守卫调用点（`mouse.rs:75`、`workspace.rs:1104`、`triggers.rs:878/1015/1737`、`defaults.rs:104`、`focus.rs:784`、`scroll.rs:317`）会吃下负高矩形；现在获得始终合法的退化值。

**验证**：`cargo fmt --all --check` 干净；两套 clippy（`--all-targets` 与 `--no-default-features --locked`，均 `-D warnings`）干净；`cargo test -p spool` = **1398 通过 / 0 失败 / 2 原有忽略**（+4 新测试）。

**未做（本票边界外）**：正性谓词的第三份拷贝 `window_frame.rs:129-135 checked_frame_size` 未收编；`triggers.rs:1015/1737` 的假 `Option` 未动。

## 验收（2026-10-06，GLM-5.3-Flash）

**通过**，无缺陷、无遗漏、无回归。

- 公式只剩一份：`actual_display_bounds` 本体零算术（`display.rs:168-171`），`menubar` 项全仓仅出现在 `bounds()`（`:140`）与 checked 公式（`:192`）。
- 合法输入两入口恒等；padding 压塌 / 负 Dock / 溢出三类均 `checked = None`、actual 退化为 `self.bounds()`，与契约一致。
- 逐点核查 15 处非测试调用点，无一处依赖旧的非法值；其中 `mouse.rs:75`（死区恒真）、`workspace.rs:1143`（夹取）、`triggers.rs:878/1015/1737`、`defaults.rs:104` 属**行为修复**，其余 `layout/scroll/focus` 属中性（旧值本就被 `checked_frame_size` 拦下）。
- 4 条新增测试鉴别力充足，满足票面三项契约。
- 独立复跑门禁：`fmt --all --check` 干净；两套 clippy 零警告；`cargo test -p spool` = **1398 通过 / 0 失败 / 2 忽略**；工作树改动仅 `src/manager/display.rs`（其余为文档）。
