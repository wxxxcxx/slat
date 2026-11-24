# 交付报告：布局比例快捷键

分支 `wxxxcxx/ratio-shortcuts`，commit `950b3076`（`feat(shortcuts): adjust the focused window's split ratio`）。

## 映射结论（代码证据）

1. **运行时 Split 总是二元。** `ContainerNode::Split` 在通用层支持 `Vec`（`crates/spool-domain/src/tree.rs:36-41`），但 Known Space 的布局投影固定是二元右倾 Spine Tree（`crates/spool-domain/src/chain.rs:173-204`，入口 `known_spaces.rs:426-428,469-471`）。多子 Split 只存在于通用构造/测试，运行时不出现。
2. **焦点与直接邻居的边界。** 链中下标 `f` 的窗口：`f < len-1` 时是 slot `f` Split 的第一个子节点，直接邻居是 `f+1`；`f == len-1` 时是 slot `len-2` Split 的第二个子节点，直接邻居是 `len-2`；`len == 1` 时没有 Split。全局槽位 = `min(f, len-2)`。
3. **ratio 的归属。** `tree_weights(slot)` 返回 `[r, 1-r]`，即 `Slot Profile[slot]` 永远是第一个子节点的份额（`chain.rs:166-170`）。第二个子节点（链尾焦点）的份额是 `1 - ratio`，写入时取反。`spine_slot_for_split_id` / `adjust_ratio` 用同一槽位映射（`chain.rs:210-219`，`known_spaces.rs:1413-1438`）。
4. **写入与边界。** `SetSlotProfileRatio` → `set_current_slot_ratio` 要求 `0<ratio<1`、`slot < max(len-1, profile.len())`（`known_spaces.rs:652-673`，`chain.rs:107-110`）；Applied 后 daemon 立即 settled layout 并持久化（`engine_host.rs:514-519`），不可读事实沿用 `LayoutFactsUnreadable` 重试（`engine_host.rs:2766-2804`）。
5. **热键落点。** 既有 `profileSet` 只接受显式 slot/ratio（`lib.rs:1122-1155`），没有焦点入口，因此新增三个 action 与 `Layout` operation，复用上面同一条写入路径。

## 文档

- spec：`.scratch/ratio-shortcuts/spec.md`
- ticket：`.scratch/ratio-shortcuts/issues/01-ratio-shortcuts.md`（Status: resolved；真机项 `待人工验收`）
- ADR：`docs/adr/0029-ratio-shortcuts-target-the-focused-neighbour-boundary.md`
- GLOSSARY：Focused Share / Ratio Preset / Ratio Step
- README、bundled default、`docs/agents/command-flow.md` 已同步

## 实现摘要

- `crates/spool-domain`：`LayoutConfig.ratio_presets/ratio_step` 与默认常量；`LayoutRatioAction`；`KnownSpaces::adjust_focused_layout_ratio`（`known_spaces.rs:711`，辅助 `focused_ratio_slot`/`next_ratio_preset` 在 `:1830,:1849`）；`EngineCommand::AdjustLayoutRatio`（`engine.rs:38,262`）；`SlotProfileEditOutcome::{NoFocusedTilingWindow,NoRatioNeighbour}`；三个 `HotkeyAction` 与 `HotkeyCommand::LayoutRatio`。
- `crates/spool-config`：`ratioPresets` 非空、有限、`0.1..=0.9`、严格递增；`ratioStep` 为 `0<v<1`；非法值整份回退并报字段/索引错误。
- `crates/spool-daemon`：`Layout` RPC operation `ratioCycle/ratioGrow/ratioShrink`（`lib.rs:48-50,1160-`）；`EngineHost` 对 no-op 记 Notice `layout ratio shortcut has no target`（`engine_host.rs:3317-3337`）；Applied 沿用布局写入与持久化。
- 未改 `spool-platform` 的窗口写入语义；未新增 CLI 子命令。

## 键位

- `alt+0` → `layoutRatioCycle`
- `alt+equal` → `layoutRatioGrow`（配置可写 `alt+=`，`KeyChord` 支持 `=`/`-` 别名）
- `alt+minus` → `layoutRatioShrink`（配置可写 `alt+-`）

三者与既有键位无冲突（`alt+1..6` 是 Space 切换）。

## 测试结果

- `cargo test -p spool-domain --lib`：201 passed
- `cargo test -p spool-config`：31 passed
- `cargo test -p spool-daemon --lib`：279 passed
- `cargo check --workspace --all-targets`：通过
- `cargo fmt --all`：已运行

覆盖：链中/链尾取反、预设环绕与严格大于、步进上下界夹紧、浮动/无焦点/单窗口 no-op、reset 快照失效、daemon 一次布局写入与 no-op 诊断、RPC operation 解析、配置默认/自定义/非法值。

未运行：全量套件、`./scripts` 护栏、`test-system` / `real-machine-regression`（按任务边界）。

## 给 owner 的真机验证步骤

1. `./scripts/build`，重启 daemon（App 或 `spool run`）。
2. 一个 Space 放 3 个平铺窗口，聚焦第 1 个（`alt+home`）；反复 `alt+0`，观察它与第 2 个窗口的边界按 `0.2 → 1/3 → 0.382 → 0.5 → 0.618 → 2/3 → 0.8 → 0.2` 变化。
3. 聚焦最后一个窗口（`alt+end`），按 `alt+0`：焦点应得到预设份额，左侧邻居得到补数（如 0.382 / 0.618）。
4. 连续 `alt+=` / `alt+-`：每次 5%，到 90% / 10% 停止。
5. `alt+g` 进入浮动层后按三个键：窗口不动，daemon 日志出现 `layout ratio shortcut has no target`（reason `noFocusedTilingWindow`）。
6. 只留一个平铺窗口再按：无写入，reason `noRatioNeighbour`。

## 说明 / 残余

- 预设列表按实现指令要求严格递增，因此早期「任意列表与顺序」收窄为「任意一组升序预设」；若要任意顺序循环，只需删除递增校验。
- 真机项保持未勾选，未声称真机通过。
