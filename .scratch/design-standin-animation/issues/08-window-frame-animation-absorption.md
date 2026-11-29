# 08: `window_frame_animation` 平铺路径收编（Q1 裁决落地）

**需要构建：** 按 owner 对 Q1 的裁决执行：平铺窗口的屏内真实窗口写不再走 app 侧插值（`place_animated`/`place_interactive_animated` 对平铺路径退场），统一层是唯一动画来源；Floating Move 与降级路径按裁决保留或关闭。配置语义与文档同步（`config effective` / `config show`、default.toml），`TransitionKind` / `WindowWriting` seam 保留不删。

**阻塞于：** 02、04、05（统一层覆盖全部原 app 侧插值的平铺入口后才可翻转，否则出现动画真空）；owner Q1 裁决。

**Status:** resolved

**Evidence:** `.scratch/design-standin-animation/evidence-08.json`

- [x] 平铺路径零 `place_animated` 调用（确定性测试：全部入口在默认配置下走 instant 写或统一层替身动画）
- [x] Floating Move 按裁决处置；`window_frame_animation` 配置键废弃或重定义（四种配置前端 + 校验器同步，ADR-0036 管线）
- [x] `OnScreenTransitionPolicy` 对平铺路径的 Animated 分支停用（seam 保留）；#109 落地行为（屏外瞬时）不受影响
- [x] 回声抑制与动画中间帧的干扰面消失（Animated 中间帧不再进入抑制窗的确定性断言或等价证据）
- [x] spec / ADR 与行为一致的文档收尾

## Answer

**逐条实现事实（2026-11-29，runtime commit `e480b1b`）：**

- **平铺路径零 app 侧插值**：`OnScreenTransitionPolicy` 不再读取 `LayoutConfig::window_frame_animation`，`transition()` 恒返回 `TransitionKind::Instant`（类型保留为平铺路径的命名 seam）。settled（`apply_layout` / `apply_settled_layout_with_transitions`）与 interactive（`apply_interactive_layout*`）两条路径共用它，因此全部入口的平铺写入都走 `place` 而非 `place_animated`。`rg TransitionKind::Animated crates/` 只剩 `write_effect` 的 match 分支（无生产者）；`TransitionKind` / `WindowWriting::place_animated` / `place_interactive_animated` seam 原样保留给 Floating Move 与未来降级路径。确定性证据：domain `tiled_on_screen_writes_stay_instant_even_with_the_app_side_switch_on`（on-screen real→real、开关 on/off 与显示器变化均 Instant 且零 animated 写）、`an_interactive_preview_never_carries_application_animation`（interactive / Slot Drag 落点共用的 preview）；daemon `a_settled_tiled_write_stays_instant_and_a_park_keeps_the_instant_port`、`every_tiled_entry_writes_through_the_instant_port`（swap / ratio / Slot Profile set / reset / InsertFocused 零 `animated-write`；manual reconcile 走同一 settled policy）。
- **Floating Move 保留、配置键重定义**：Floating Move 无替身，按 Q1 推荐“仅保留给 Floating Move 与降级路径”保持现状，仍是唯一读取 `windowFrameAnimation` 的路径（`EngineHost::write_floating_frame`）。键**重定义**而非废弃：类型、四种配置候选（`config.toml` / `config.yaml` / `config.yml` / `config.json`，其中 yml 是 YAML 别名）与 canonical 校验器不变，`config show` / `config effective` 输出不变；只更新 `LayoutConfig` 字段文档、`default.toml` 注释与 ADR/spec，明确该键只影响 Floating Move。确定性证据：`a_floating_move_keeps_the_application_animation_switch`（开关 on 走 animated 端口、off 走 instant 端口）。
- **组合开关的行为变化（记明）**：`layoutTransitionAnimation=false` + `windowFrameAnimation=true` 时，平铺窗口的屏内布局变更从「应用自己补间」变为「瞬时跳变」——替身 tween 因前者关闭，app 侧插值因后者对平铺路径退场，两条动画来源都不存在。`layoutTransitionAnimation=true` 时过渡由替身时间线承载；`windowFrameAnimation` 现在只影响 Floating Move。这是键重定义后的实际语义，非本次实现意外。
- **OnScreenTransitionPolicy 的 Animated 分支停用、seam 保留**：policy 从 `{ screen_bounds, animated }` 收缩为无状态命名 seam，构造点全部改为 `OnScreenTransitionPolicy::new()`；`TransitionKind::Animated` 与 `WindowWriting` 端口未删。屏外瞬时契约不变：park / proxy reveal / restore 仍走 `Instant`（`park_and_proxy_reveal_stay_instant_with_animation_enabled` 原样通过），#109 的「屏外瞬时」腿不受影响。
- **回声抑制干扰面消失**：`LayoutGeometryEcho` 删除 `animated` 字段与 `ANIMATED_GEOMETRY_ECHO_BURST`（400ms），`for_transition` 恒用 100ms `LAYOUT_GEOMETRY_ECHO_BURST`，`decide` 只剩严格 WindowServer 帧比较。由于没有任何生产路径再产出 `Animated`，app 动画中间帧不可能进入抑制窗；原 `an_animated_echo_absorbs_an_intermediate_frame_and_outlives_an_instant_burst` 随其唯一生产路径一并删除，`an_absorbed_layout_geometry_echo_leaves_one_info_diagnostic_per_round` 继续覆盖吸收/失配路径。
- **文档收尾**：ADR-0041 决策 5 与后果、ADR-0042 后果、`spec.md`（与统一层关系、测试决策、补充说明）已改为「平铺无条件 instant、键仅管 Floating Move、回声 400ms 分支删除」。票 09 新增一条 `待人工验收`：默认配置下无 app 侧插值/无双重过渡、`windowFrameAnimation` 开关不改变平铺行为。
- **测试计数**：domain 358→359（+1 interactive preview；1 个改名）；daemon 634→636（运行时提交 635：删 1 个 animated echo、+Floating Move 重定义、+全部入口 instant 端口、1 个改名；评审收口再 +1 后继断言 `a_tiled_write_arms_only_the_instant_echo_burst`）；platform 325 不变。`cargo test --workspace` 1501 passed / 23 suites；`./scripts/check` exit 0；`cargo fmt --all` 干净。3 个改名/删除的 Rust 测试身份已记入 `layoutconvergencetests-1` 的 replacement。
- **真机**：本票验收全部为确定性测试；「默认配置下平铺入口无 app 侧插值、无双重过渡；`windowFrameAnimation` 开关前后平铺行为不变」已登记票 09 `待人工验收`，本票未运行任何真机用例。

## Comments

- 2026-11-29：实现完成。平铺路径收编为无条件 instant 写，`windowFrameAnimation` 重定义为 Floating Move 专用；回声抑制的 400ms animated 分支删除。真机项归票 09。
- 2026-11-29：双轴评审收口。规格/ADR/open-questions 属于 runtime change，已并入 runtime commit（e480b1b）而非 evidence-only 后代；修正三处仍称 policy 会选择 Animated 的过期注释（`write_effect`、`ParkedLandingWriter`、ADR-0042 背景）；`every_tiled_entry_writes_through_the_instant_port` 补 InsertFocused 入口。`OnScreenTransitionPolicy` 名称按票面验收保留（其文档已说明不再判 on-screen、恒 Instant）。
- 2026-11-29：第二轮评审收口。恢复 ADR-0041 决策 5/后果与 ADR-0042 差距 3/后果的落笔原文，票 08 更新改为带日期的补记；`cd98c76` 陈旧引用改 `e480b1b`；Answer 补记组合开关（`layoutTransitionAnimation=false` + `windowFrameAnimation=true` → 平铺瞬时跳变）的行为变化；`every_tiled_entry_writes_through_the_instant_port` 五个入口逐项断言结果；layout.rs 三处过期注释改为当前行为；为被删的 animated echo 测试补真后继断言 `a_tiled_write_arms_only_the_instant_echo_burst` 并更新 ledger 映射（daemon 636）。

