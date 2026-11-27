# 05 — 把手迁入 Underlay：绘制与输入一起搬

Status: ready-for-agent
Blocked by: 03 — Underlay 画板
Requires: macos-27, accessibility, input-monitoring

Type: task

## 用户可见结果

Split Handle 与 Slot Drag Handle 画在普通窗口下方的 Underlay 里，不再浮在窗口之上。可见把手像素上的点击仍开始原有拖动；被窗口盖住的把手像素不响应，点击落到窗口；屏幕其余像素照旧穿透。鼠标在可见把手上仍显示对应 resize 光标，点击不抢走下面应用的键盘焦点。

## 为什么要一起搬（切片理由）

只搬绘制、把输入留在 Floating overlay 会制造**不可见的命中区**：overlay 的 input shape 仍覆盖把手矩形，但用户看到的把手在窗口下方，点击会被透明 overlay 吃掉。因此本票把绘制与输入作为同一条纵向切片，不拆成两张票。

## 要做的

1. **绘制迁入 Underlay**（`crates/spool-platform`）
   - 把 `OverlayWindow` 的 `slot_layer` / `splits` / `decoration` 注册表中属于把手的部分（`crates/spool-platform/src/overlay.rs:364-377`、`:458-552`）迁到 03 的 `UnderlayPanel`；Overlay 只留下拖拽轮廓与目标高亮（`:554-612`）。
   - placement 类型与几何函数不变（`SlotDragHandlePlacement` / `SplitHandlePlacement`）；焦点变化只移动 layer。
   - 把手 layer 的 z-order 在 band 之上；`maximized` 边框与 band 之下/之上关系按可见结果定，但不能进入 input shape。
2. **Underlay 接管输入**
   - Underlay 面板改为 borderless non-activating panel（参照 `interaction_panel`，`crates/spool-platform/src/overlay.rs:805-823`）：`setIgnoresMouseEvents(false)`、`setBecomesKeyOnlyIfNeeded(true)`、透明、无阴影、`BelowNormal(1)`。
   - 把 `input_shape::apply_to_window`（`crates/spool-platform/src/input_shape.rs:104-125`）装到 Underlay 的 window number；形状 = 当前 Space 的 Slot Drag Handle + 全部 Split Handle 矩形的静态并集，窗口局部左上坐标（`window_local_rects`，`:78-87`）；空列表 = 整窗穿透。
   - 拖动期间的形状冻结语义沿用 `ShapeState`（`overlay.rs:240-275`）：开始拖动时的并集保持到 mouse up，不因指针离开把手缩小。
   - 把手矩形之外、以及被窗口盖住的像素必须穿透；不通过把 Underlay 抬到窗口之上来「修复」遮挡。
3. **路由与组合根**（`crates/spool-daemon`）
   - `InteractionPresenting` 的每 Space 入口（`crates/spool-daemon/src/level_dispatch.rs:27-70`）改为驱动 Underlay；`SystemInteraction` 可以保留 pointer/cursor 协调，但不再持有把手 layer 与形状。
   - `ensure_overlay` 的 `input_shape_ready()` 门槛（`crates/spool-platform/src/system_interaction.rs:264-272`）迁移到「是否绘制/启用把手」：能力不可用时 Underlay 仍画 band，但不画把手、不装形状（fail closed，无死 UI、无第二套 presenter），并记录 `desktop` 诊断。
   - `retain_split_handle_spaces` / `clear_interaction_presentation` 的语义保持不变，只是目标改成 Underlay。
4. **光标与 first-mouse**
   - 可见把手上的 hover 仍产生横向/纵向 resize 光标，离开恢复 arrow；不得粘住。
   - 点击把手不激活 Spool、不抢下面应用的键盘焦点；mouse moved 事件仍可用。
5. **诊断**
   - 暴露 Underlay 的 window number、input shape 矩形、把手 layer 数；system probe 对 input shape 的断言从 overlay 改为 Underlay。

## 验收

- [ ] 一个 Space 的 Slot Drag Handle 与全部 Split Handle 都是 Underlay 内的 layer；Overlay 不再有把手 layer。
- [ ] Underlay 的 input shape 恰好等于把手矩形并集（窗口局部、左上原点、points），绝不包含 band、拖拽轮廓或 maximized 边框；无把手时为空。
- [ ] 空形状时整窗穿透；拖动期间形状冻结；mouse up 后按最新 placement 重算；这些都有确定性测试（沿用 `input_shape` 的纯函数与形状状态机）。
- [ ] `SLSSetWindowEventShape` 装到 `BelowNormal` 窗口后，确定性代码路径不再假设 Floating；能力不可用时把手不绘制、不装形状并留诊断，不创建第二套 presenter。
- [ ] daemon 的 fake presenter 仍观察到与今天相同的 placement 调用序列；只有绘制/输入目标改变。
- [ ] 旧 overlay 把手测试若不适用，同一提交更新 `.scratch/rust-core-rewrite/test-ledger.toml` 并写明可执行替代 evidence。
- [ ] `cargo test -p spool-platform`、`cargo test -p spool-daemon`、`cargo test -p spool-domain` 与 `./scripts/check` 通过。

## 测试范围

```shell
cargo test -p spool-platform
cargo test -p spool-daemon
cargo test -p spool-domain
./scripts/check
```

## 真机项

- [ ] 待人工验收：可见把手像素点击能开始 Slot Drag / Split Handle 拖动；拖动可离开把手并正常结束。
- [ ] 待人工验收：被普通窗口/浮动窗口盖住的把手像素不响应，点击落到覆盖它的窗口；屏幕其余像素穿透。
- [ ] 待人工验收：hover 光标正确、不粘住；点击把手不抢下面应用的键盘焦点。
- [ ] 待人工验收：`input shape` 私有能力在 `BelowNormal` 窗口上确实生效（不是只在 Floating 自检窗口上生效）。

## 执行说明

从干净 worktree 起步；只跑相关 crate。真实命中行为不能由纯函数测试替代，真机项保持 `待人工验收`。提交前 `./scripts/check`。
