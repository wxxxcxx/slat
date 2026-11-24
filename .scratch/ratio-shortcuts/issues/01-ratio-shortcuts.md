# 01: 焦点窗口布局比例快捷键（预设循环 + 步进增减）

Status: resolved
Blocked by: none
Requires: none

**需要构建：** 三个作用于焦点平铺窗口的比例快捷键：`layoutRatioCycle`（下一个预设）、`layoutRatioGrow` / `layoutRatioShrink`（按步长增减）。调节对象是焦点窗口与**直接邻居**之间那条分割线（最内层包含焦点的 Split）；配置值与动作都表示**焦点窗口自己的份额**，焦点是 Split 第二个子节点时写入取反。这是完整的端到端垂直切片：配置解析、domain 计算、热键路由、布局写入与诊断。

## 调研依据

见 `.scratch/ratio-shortcuts/spec.md` 的「调研结论」。要点：

- 运行时是二元 Spine Tree（`crates/spool-domain/src/chain.rs:173-204`）；焦点窗口对应的槽位是 `min(chain_index, len-2)`，`ratio` 是第一个子节点的份额（`chain.rs:166-170`）。链尾窗口是第二个子节点，因此取反。
- 写入走既有 `EngineCommand::SetSlotProfileRatio` 的同一 Slot Profile 路径 → `SlotProfileEdited::Applied` → `apply_current_layout` + `persist_slot_profiles`（`crates/spool-daemon/src/engine_host.rs:514-519`）；事实不可读时沿用 `LayoutFactsUnreadable` 重试（`engine_host.rs:2766-2804`）。
- 既有 `operation=profileSet` 需要显式槽位，没有焦点窗口入口；因此新增三个 hotkey action 与 `Layout` RPC operation。

## 期望行为

- `LayoutRatioAction::{Cycle, Grow, Shrink}` + `EngineCommand::AdjustLayoutRatio`；`KnownSpaces::adjust_focused_layout_ratio` 解析焦点、槽位、子节点索引与份额，写入 Slot Profile。
- Cycle：切到严格大于当前份额的最小预设（`1e-9` 容差），越过最后一项环绕到第一个。Grow/Shrink：`share ± ratioStep`，夹在 `0.1..=0.9`；到边界仍返回 `Applied` 且不改 Profile。
- 浮动焦点 / 无焦点 → `noFocusedTilingWindow`；单窗口链 → `noRatioNeighbour`；无当前 Space → `noActiveSpace`。三者都不写窗口，daemon 记 engine Notice 诊断（`reason`、`action`），RPC 返回 `outcome`。
- 配置：`ratioPresets`（默认 `0.2, 1/3, 0.382, 0.5, 0.618, 2/3, 0.8`，非空、有限、严格递增、每项 `0.1..=0.9`）与 `ratioStep`（默认 `0.05`，`0 < v < 1`）。非法值让整份配置回退并报明确错误。
- 热键：`layoutRatioCycle` = `alt+0`；`layoutRatioGrow` = `alt+equal`（可写 `alt+=`）；`layoutRatioShrink` = `alt+minus`（可写 `alt+-`）。均未被既有键位占用。经 `Layout` RPC 的 `ratioCycle` / `ratioGrow` / `ratioShrink` 到达 daemon。
- daemon 对 no-op 记一条 engine Notice 诊断。

## 不做什么

- 不新增 CLI 子命令；`spool layout profile set` 仍是显式槽位入口。
- 不改 Split Handle、Slot Drag、平台写入或 collection behavior。
- 不持久化「焦点份额」；唯一持久事实仍是 Slot Profile。
- 不运行真机 probe。

## 验收

- [x] `crates/spool-domain`：`LayoutRatioAction` 与 `KnownSpaces::adjust_focused_layout_ratio`；覆盖前半/后半取反、链中窗口选择自己的 Split、下一个预设、环绕、步进夹紧、浮动焦点/无焦点/单窗口 no-op、reset 快照失效。
- [x] `crates/spool-config`：`ratioPresets` / `ratioStep` 默认值、自定义值、非法值错误；bundled default 与 README 同步；`alt+=` / `alt+-` 别名。
- [x] `crates/spool-domain` + `crates/spool-daemon`：三个动作解析、`Layout` RPC operation 路由、`EngineHost` 触发一次布局、持久化与 no-op 诊断。
- [x] `cargo test -p spool-domain -p spool-config -p spool-daemon` 通过。
- [x] GLOSSARY 增补 Focused Share / Ratio Preset / Ratio Step；ADR-0029 记录边界与取反决策；command-flow 更新。
- [ ] 待人工验收：真机按 `alt+0` / `alt+=` / `alt+-` 验证循环、取反、步进夹紧与浮动焦点 no-op（步骤见 spec）。

## Answer

**调研。** 用代码证据确认运行时布局是二元右倾 Spine Tree（`chain.rs:173-204`），焦点窗口 `f` 的最内层 Split 槽位是 `min(f, len-2)`；非链尾窗口是第一个子节点（份额 = slot ratio），链尾窗口是第二个子节点（份额 = 1 − slot ratio）。既有 `layout profile set` 只能带显式槽位，没有焦点入口，因此新增 action 并复用 `SlotProfileEdited` 的 apply/persist 与重试路径。

**实现。**
- domain：`LayoutConfig` 新增 `ratio_presets` / `ratio_step` 与默认常量；`KnownSpaces::adjust_focused_layout_ratio` 负责焦点→槽位→子节点索引、份额换算、Cycle/Grow/Shrink 与夹紧；`SlotProfileEditOutcome` 新增 `NoFocusedTilingWindow` / `NoRatioNeighbour`；`EngineCommand::AdjustLayoutRatio`。
- config：`ratioPresets` 要求非空、有限、`0.1..=0.9`、严格递增；`ratioStep` 要求 `0 < v < 1`。bundled default、README、GLOSSARY、ADR-0029、command-flow 同步。
- hotkey/RPC：新增 `layoutRatioCycle/Grow/Shrink` action 与 `HotkeyCommand::LayoutRatio`；`alt+0` / `alt+equal` / `alt+minus`（`KeyChord` 接受 `=` / `-` 别名）；`Layout` RPC operation `ratioCycle/ratioGrow/ratioShrink`。
- daemon：`EngineHost::execute` 对比例快捷键的 no-op 记 Notice 诊断 `layout ratio shortcut has no target`；Applied 沿用 `apply_current_layout` + `persist_slot_profiles`。

**测试。** `cargo test -p spool-domain --lib` 201 passed；`cargo test -p spool-config` 31 passed；`cargo test -p spool-daemon --lib` 279 passed；`cargo check --workspace --all-targets` 通过。覆盖：链中/链尾取反、预设环绕与跳过、步进上下界、浮动/无焦点/单窗口 no-op、reset 快照失效、daemon 一次布局写入与 no-op 诊断、RPC operation 解析。未运行全量套件、护栏与真机 probe（按任务边界）。

**残余。** 预设列表按实现要求必须严格递增，因此「任意顺序循环」收窄为「任意一组升序预设」；若要放开，只需删除递增校验。真机行为未验证，见未勾选验收项。
