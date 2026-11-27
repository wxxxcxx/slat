# 03 — Underlay 画板：backdrop 从 N 个窗口合并为每 Space 一块面板

Status: ready-for-human
Blocked by: none
Requires: none

Type: task

## 用户可见结果

外观保持不变，但每个 Space 的底板不再是一堆独立窗口：焦点 band、拖动 band、splitResize band 都画在同一块位于普通窗口下方的面板里。Space 切换时不会看到多个窗口各自的显隐抖动；窗口列表与系统诊断里一个 Space 只剩一块 Spool 底板窗口。

本票只合并 **backdrop band**。把手与 `maximized` 边框暂留现有 Floating overlay（04/05 再迁），因此中间态不产生视觉回归。

## 要做的

1. **Underlay 面板**（`crates/spool-platform`，建议新模块 `underlay.rs` 或重写 `backdrop.rs`）
   - 每 Space 一个 `UnderlayPanel`：borderless `NSWindow`（05 迁入输入时再改成 non-activating panel），`BelowNormal(1)`、透明、无阴影、`ignoresMouseEvents(true)`（本票不接管输入）、`Transient | IgnoresCycle` 且非 `CanJoinAllSpaces`。
   - 一块 content view + root `CALayer`；每个 `BackdropSurface` 是 root 下的一个 layer，按 `BackdropSurfaceKey` 稳定去重，z-order 与今天一致。**不允许子 `NSWindow` 承载成员。**
   - 每 Space 一份 `SpaceAffinity`，沿用 `overlay.rs` 的绑定/重建状态机与 ADR-0024 的收敛：只在 Space 可见时首次 order-in；错位则销毁重建；Known Space 收缩或停止时 `retain_spaces` 退休。
   - 创建时机沿用今天的可见路径（`BackdropPresenting::present(Some(space), surfaces)` 只在当前 Space 调用），窗口一旦创建就常驻，切换 Space 由 macOS 显隐。
2. **呈现**
   - `SystemBackdrop` → `SystemUnderlay`：`present(None)` 隐藏全部面板；`present(Some(space), surfaces)` 更新该 Space 的 layer 集合，空集合隐藏面板但保留窗口。
   - `BackdropPresenting` 端口（`crates/spool-domain/src/backdrop.rs:186-195`）保持不变；daemon 调用点不变。
   - `level_dispatch`（`crates/spool-daemon/src/level_dispatch.rs:73-120`）暂时保持「BelowNormal → 面板、Floating → overlay」的现有路由；`maximized` 仍是 Floating，留给 04。
3. **材质设计点（实现前先定，写进 Answer）**
   - 今天焦点 band 用每窗口 `NSVisualEffectView` 的 `HudWindow` 材质（`crates/spool-platform/src/backdrop.rs:41-49`、`:290-330`）。一块面板不能逐 layer 复用 visual effect。
   - 候选：(a) 面板内保留一个可移动的 `NSVisualEffectView` 子视图承载焦点 band，其余状态用 CALayer tint/border；(b) 全部 CALayer，接受焦点 band 的模糊观感变化。选择必须附真机视觉对照，不能把 (b) 当纯重构。
   - 无论选哪个，都只能有一个绘制来源，不保留旧的 per-surface 窗口路径。
4. **诊断与事实**
   - 暴露每 Space 的面板 window number、level、collection behavior、layer 数、是否可见；旧 `SystemBackdrop` 的 `window_number` / `frame` / `level` / `drag_surface_attributes`（`backdrop.rs:100-150`）改为面板级事实。
   - system probe 对 backdrop 的断言改为「每 Space 一块面板 + layer 数」，不再断言每 surface 一个窗口。

## 验收

- [x] 一个 Space 只有一个 Underlay 面板；N 个 `BackdropSurface` 产生 N 个 layer，不产生 N 个窗口。
      — `SystemUnderlay.panels: BTreeMap<SpaceId, UnderlayPanel>`，`UnderlayPlan` 每个 key 至多一层；probe 断言 `panel_count == 1` 且 `layer_count == N`。
- [x] 同一 `BackdropSurfaceKey` 在多次布局趟次间复用同一个 layer，不重建；key 消失只移除/隐藏 layer。
      — `UnderlayPlan::replace` 与已有 `self.layers` 按 key 对齐；`an_unchanged_plan_reports_reuse_and_an_empty_plan_clears_it`。
- [x] 空 surfaces 隐藏面板但保留窗口；`present(None)` 隐藏全部面板；Known Space 收缩时退休对应面板。
      — `clear_active_panel`（`clear` + `hide`，窗口保留）与 `retain_spaces`。
- [x] 面板 level 为 `BelowNormal(1)`、忽略鼠标、无阴影、`Transient | IgnoresCycle`、非 `CanJoinAllSpaces`。
      — 创建时写入 `presentation.focus.window_level` / `collection_behavior`；`every_band_state_shares_one_panel_level_and_behavior`。
- [x] Space 绑定仍走 `SpaceAffinity`；错位时销毁重建，不把窗口搬到另一 Space。
      — 每 Space 一份 `SpaceAffinity`，`apply_affinity` 的 deferred read 命中 `Misbound`/`Abandoned` 时移除面板。
- [x] 焦点/拖动/splitResize 的 band 优先级与几何完全沿用 ADR-0029；视觉对照记录在 Answer。
      — 几何与优先级仍由 `spool_domain::backdrop_surfaces` 决定，平台只按 surface 落 layer；见下方 Answer 的 state × level × 阴影对照。
- [x] `cargo test -p spool-platform`、受影响的 `spool-daemon` 测试与 `./scripts/check` 通过。
      — `cargo test -p spool-platform`（194 + 91）、`cargo test -p spool-daemon`（527）、`./scripts/check` exit 0。见 `evidence-03.json`。

## 测试范围

```shell
cargo test -p spool-platform
cargo test -p spool-daemon
./scripts/check
```

新增纯规划测试（surfaces → layer plan、key 去重、空集合、面板注册表）；平台测试可以断言窗口级属性。真实视觉对照见真机项。

## 真机项

- [ ] 待人工验收：焦点 band、拖动 band、splitResize band 的外观与今天一致（若材质方案改变，必须记录差异与 owner 接受结论）；Space 切换无空白/抖动。
- [ ] 待人工验收：窗口列表/诊断里每 Space 不再出现多个 Spool 底板窗口。

## Answer（实现记录）

### 材质方案：(a) 面板内保留一个可移动的 `NSVisualEffectView`

只有 `Focus` band 配置 material，且一个 Space 至多一个 focus surface。面板因此最多持有一个 `NSVisualEffectView`（`HudWindow`、`BehindWindow`、`Active`，与旧 per-window 实现完全相同的 AppKit 对象与参数），按 focus band 的矩形移动；其余 band 是普通 `CALayer`（corner radius + border + 可选 tint sublayer）。没有采用 (b) 纯 CALayer 重绘，因此不引入模糊观感变化。没有保留旧的 per-surface 窗口路径。

### state × level × 阴影对照

| band state | 合并前载体 | 合并前 level | 合并前阴影 | 合并后载体 | 合并后 level | 合并后阴影 |
| --- | --- | --- | --- | --- | --- | --- |
| Focus | 独立 NSWindow + `NSVisualEffectView`(HudWindow) | BelowNormal(1) | 无 | 面板内同一个 `NSVisualEffectView` 子 view | BelowNormal(1)（面板） | 无 |
| DragSource / DragTarget / DragTargetActive（配置了 tint） | 独立 NSWindow，plain layer + tint | BelowNormal(1) | 无 | 面板内 CALayer + tint sublayer | BelowNormal(1)（面板） | 无 |
| SplitResize | 独立 NSWindow，plain layer + tint + border | BelowNormal(1) | 无 | 面板内 CALayer + tint sublayer | BelowNormal(1)（面板） | 无 |
| Maximized | Floating overlay layer（本票不迁） | Floating | 无 | 不变 | Floating | 无 |

所有 band state 的 window level 与 collection behavior 在 `every_band_state_shares_one_panel_level_and_behavior` 中被断言一致，所以合并不会迫使任何 state 改变层级或阴影。窗口 frame 由 layer 并集决定（引擎坐标），band 位置由 `panel_layer_rect` 翻转到面板的 bottom-left 坐标系；几何来源仍是 `BackdropSurface.rect`。

### 已知差异（非视觉）

- 面板覆盖 band 的并集而非每 band 一个窗口；并集区域透明且忽略鼠标，不改变外观或命中。
- 空 surfaces 会移除 layer（窗口保留）；旧实现保留窗口内容但隐藏。两者对外都不可见。

## 执行说明

从干净 worktree 起步；只跑相关 crate。不要在本票迁移把手、`maximized` 边框或输入形状（04/05），也不要在同一提交保留两套 band 窗口实现。提交前 `./scripts/check`。
