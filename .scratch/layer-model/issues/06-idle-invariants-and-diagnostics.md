# 06 — 静止态诊断与不变式：Overlay 零可见图层，Underlay 只有该画的常驻物

Status: ready-for-agent
Blocked by: 03 — Underlay 画板；04 — maximized ring；05 — 把手输入迁入 Underlay
Requires: none

Type: task

## 用户可见结果

没有新的视觉效果。它保证静止时不会出现透明的点击陷阱、残留反馈或幽灵窗口：没有手势/动画时，Overlay 没有任何可见图层、输入形状为空、不拦截任何点击；Underlay 只画当前真正成立的常驻成员（band、把手、maximize 边框），代理只在需要时 `Shown`。这些事实从此可以被诊断与 probe 直接断言，而不是靠人眼猜。

## 要做的

1. **可观察事实**（`spool-platform`）
   - Underlay：每 Space 的 window number、level、collection behavior、可见 layer 数、各 layer 的 key/state/rect、input shape 矩形、是否可见。
   - Overlay：可见 layer 数（应可为零）、input shape 矩形（应为空）、window 是否仍在场（ADR-0028 允许常驻窗口存在）。
   - Proxy：常驻实例数 vs `Shown` 数、每个 proxy 的状态与窗口号。
   - 沿用 `com.spool` 的 `desktop` / `engine` 诊断类别；只在状态变化或 probe 读取时产出事实，不新增高频日志。
2. **不变式断言**
   - 静止（无手势、无动画、无 maximize）：Overlay 零可见 layer、空 input shape；Underlay 的 layer 集合等于当前 band + 把手（+ maximize 时的边框）；没有 `Shown` 的代理不在点击路由里（`stand_in_at` 不命中）。
   - 常驻画板「等同不存在」的判据是：零可见 layer + 空 input shape + 不拦截点击；不要求销毁常驻窗口（ADR-0028 的常驻原则保留）。
   - 代表性、可机器检查的断言优先放在 presenter 的公开事实与 system probe 上；不要只写注释。
3. **测试与账本**
   - 新增确定性测试覆盖：无 surfaces/placement 时 Overlay 零 layer、空 shape；Underlay 空表面时零 layer；maximize 结束后边框 layer 消失；proxy 隐藏后不再出现在 `presented_*`/点击路由。
   - 若删除、合并或改名旧测试，同一提交更新 `.scratch/rust-core-rewrite/test-ledger.toml` 并写可执行替代 evidence。
4. **probe**
   - 更新 system probe 对 backdrop/overlay/stand-in 属性的断言以匹配三层模型；旧的「每 surface 一个窗口」「overlay 承载把手」断言删除或改写。

## 验收

- [x] 静止态下 Overlay 可见 layer 数为 0、input shape 为空；有确定性测试。
  - `OverlayPanelFacts`（`visible_layer_count` / `layers` / `input_shape_rects` / `ignores_mouse_events`）+ 纯函数 `overlay_decorations`；测试 `overlay::{no_surfaces_means_no_overlay_layers, resident_band_states_never_reach_the_overlay, drag_states_draw_an_outline_and_their_removal_leaves_none, the_overlay_never_installs_an_input_shape}` 与 `layers::an_idle_space_breaks_no_rule`。
- [x] Underlay 的 layer 集合与当前 Space 的常驻成员一一对应；无成员时 0 个可见 layer，窗口可仍在场。
  - `UnderlayPanelAttributes.layers`（key/state/rect/hidden/z）与 `visible_layer_count`；`layers::the_underlay_band_set_must_match_the_engine_members`、`underlay::{an_idle_space_draws_no_layer_and_installs_no_shape, the_band_layer_set_is_exactly_the_surface_set}`。
- [x] `maximized` 边框 layer 只在 maximize 模式存在；退出后立即消失。
  - `underlay::the_maximized_border_disappears_when_the_mode_ends`（同一次 `replace` 里边框消失）。
- [x] 隐藏的 proxy 不出现在 `presented_*`、`stand_in_at`、点击路由或 Space 对账集合中；常驻数单独暴露。
  - `ProxyFacts` / `ProxyInventory`（`resident` vs `shown`，逐 proxy 状态与窗口号）经 `StandInPresenter::proxy_inventory`、`EngineStandIns::proxy_inventory` 暴露；`standin_host::a_hidden_proxy_is_resident_but_present_nowhere_else`。
- [x] system probe 的三层模型断言可在真机运行；旧断言不再引用已删除的窗口形态。
  - 新增 `interaction::verify_idle_layer_contract`（Overlay idle）与 `verify_slot_drag_backdrop_contract` 内的 Underlay idle 断言；`assert_proxy_inventory` 断言 stand-in 常驻数；旧的「overlay 承载把手 / Slot Drag 手柄是 overlay layer」注释改写为 Underlay 面板。真机执行仍待 07。
- [ ] 测试账本在删除/合并/改名时同步；`./scripts/check` 通过。
  - 本票只新增测试，无删除/合并/改名，`test-ledger.toml` 无需改动；`./scripts/check` 按派发约束未在本票运行，留给合入时的全量。
- [x] 不新增运行时高频日志；诊断字段命名与既有 `desktop`/`engine` 类别一致。
  - 只新增按需读取的 presenter 事实（probe 读取时读），未新增运行期诊断事件；既有 `desktop` 类别事件不变。

## 测试范围

```shell
cargo test -p spool-platform
cargo test -p spool-daemon
cargo test -p spool-domain
./scripts/check   # 派发约束：本票不跑，合入时全量跑
```

## 真机项

- [ ] 待人工验收：在真机上运行更新后的 probe，确认静止态没有可见残影、没有点击被吞；该结论不能用确定性测试替代。

## 执行说明

从干净 worktree 起步；只跑相关 crate。本票不改视觉与交互语义，只把已有不变式变成可观察事实；如果发现某条不变式实际不成立，先记录并停下，不要用放宽断言来「修绿」。
