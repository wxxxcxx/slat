# 02: Slot Drag Handle 迁回 Overlay——绘制与输入一起搬

Status: ready-for-agent
Blocked by: 01 — hover 判定与命中区域（可见差集纯函数与显现状态机）
Requires: macos-27, accessibility, input-monitoring

Type: task

**需要构建：** 用户在正常布局（有窗口盖住 Slot 顶部 padding 带）下，hover 到聚焦 Slot 顶部可见区域时把手显现并可点击开始 Slot Drag；把手未显现时该区域及整屏其余像素全部穿透到下层窗口；Split Handle 行为与今天完全一致（仍画在 Underlay）。绘制与输入作为同一条切片迁移，避免制造不可见命中区。

## 要做的

1. **绘制迁回 Overlay（`crates/spool-platform`）**
   - Slot Drag Handle 的 placement 与 layer 从 `UnderlayPanel`（`crates/spool-platform/src/underlay.rs:544` `update_slot_drag_handle_for_space`、`:575` `update_slot_drag_handle`、`HandlePlan.slot`）迁回 `OverlayWindow` 的 layer 注册表；Split Handle 的注册与入口原地不动。
   - `panel_frame` / input rects 计算中 slot 部分移出 Underlay：Underlay 的把手集合只剩 Split Handle。
2. **输入迁回 Overlay（ADR-0029 私有 input shape 语义原样沿用）**
   - input shape 装回 Floating 窗口号（`input_shape::apply_to_window` 不假设层级，#05 票已验证）；形状 = **显现中**把手的 hit rect 经 01 差集裁剪后的可见矩形集合，**不再包含 Split Handle**（它们留在 Underlay 各自的形状里）。
   - 显现前 Overlay 空形状整窗穿透（静止态零输入不变式）；拖动开始后形状冻结沿用现行 `ShapeState`（mouse down 冻结、mouse up 重算），拖动中把手保持显现。
   - Overlay 面板在装好形状前保持 `ignoresMouseEvents`；形状安装失败 fail closed：把手不显现、空形状穿透、写 `desktop` 诊断（对齐 #05 票的 `fail_handles` 语义，目标改为 Overlay）。
3. **路由（`spool-daemon`）**
   - `InteractionPresenting` 的 slot 入口改为驱动 Overlay：显隐、shape rects、（03 接手前先用现有样式绘制）；split 入口继续走 Underlay，两路并存不互相清场。
   - `clear_interaction_presentation` / `retain_handle_spaces` / `release_drag_freeze` 语义保持，目标分裂为「Overlay 的 slot 部分 + Underlay 的 split 部分」。
4. **光标与 first-mouse 不回退**：显现把手上按拖动方向给方向光标（#113），离开恢复 arrow 不粘住；点击把手不激活 Spool、不抢下层应用键盘焦点。
5. **诊断与探针口径**：静止态不变式断言（`verify_idle_layer_contract`）更新为「Overlay 空形状、无把手 layer；Underlay 仍有 split layers」；system probe 的把手断言从 Underlay 改为 Overlay。

## 验收

- [x] Slot Drag Handle 是 Overlay 内 layer；Underlay 不再持有 slot 成员；Split Handle 绘制与输入路径零改动（daemon fake presenter 的 split 调用序列不变）。
- [x] input shape = 显现中把手 hit rect 的可见差集矩形集合；隐藏/空差集时整窗穿透；band、拖拽轮廓、maximized 边框永不进 shape。纯函数 + 形状状态机测试覆盖。
- [x] 显现前静止态：Overlay 零可见把手 layer、零输入形状；`verify_idle_layer_contract` 断言更新并在确定性测试中通过。
- [x] fail closed：形状不可用时把手不显现、Overlay 穿透、有 `desktop` 诊断；不创建第二套 presenter。
- [x] 删除/搬移旧 Underlay slot 测试时同一提交更新 `.scratch/rust-core-rewrite/test-ledger.toml` 并写明可执行替代 evidence。
- [ ] `cargo test -p spool-platform`、`cargo test -p spool-daemon`、`cargo test -p spool-domain`、`./scripts/check` 通过。
- [ ] 待人工验收：正常布局下 hover 显现的把手点击开始 Slot Drag；未显现时把手区域点击落到下层窗口；被盖像素点击穿透；Split Handle 在接缝上仍可点、可拖。

## Comments
