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

- [x] 一个 Space 的 Slot Drag Handle 与全部 Split Handle 都是 Underlay 内的 layer；Overlay 不再有把手 layer。
      — `UnderlayPanel.slot_layer` / `split_layers`；`OverlayWindow` 只剩 `decorations`，`interactive_layer_count` / `shape_rects` / `present_slot_handle` / `present_split_handles` 全部删除；`overlay::tests` 不再引用把手。
- [x] Underlay 的 input shape 恰好等于把手矩形并集（窗口局部、左上原点、points），绝不包含 band、拖拽轮廓或 maximized 边框；无把手时为空。
      — `HandlePlan::input_rects` 是唯一来源，经 `ShapeModel::desired` → `window_local_rects`；`underlay::the_input_shape_is_exactly_the_handle_rectangles`、`a_handle_outside_every_band_expands_the_panel_frame`、`input_shape::no_handles_produce_an_empty_shape_that_passes_every_click_through`。
- [x] 空形状时整窗穿透；拖动期间形状冻结；mouse up 后按最新 placement 重算；这些都有确定性测试（沿用 `input_shape` 的纯函数与形状状态机）。
      — `ShapeModel` 冻结的是 mouse down 时的引擎坐标矩形，面板改 frame 只重新换算局部坐标；`input_shape::a_drag_freezes_the_shape_and_mouse_up_uses_the_latest_placements`、`a_frozen_gesture_follows_the_panel_and_still_ends_on_the_latest_placements`、`no_handles_produce_an_empty_shape_that_passes_every_click_through`。
- [x] `SLSSetWindowEventShape` 装到 `BelowNormal` 窗口后，确定性代码路径不再假设 Floating；能力不可用时把手不绘制、不装形状并留诊断，不创建第二套 presenter。
      — 面板是 `NSPanel` + `Borderless | NonactivatingPanel`，level 取 `presentation.focus.window_level`（`BelowNormal(1)`）；`input_shape` 只按 window number 安装，无层级假设。`SystemUnderlay::fail_handles` 与 `new_with_handles(handles_enabled: false)` 都清空把手、保持 `ignoresMouseEvents`、写 `desktop` 诊断；probe 的 fail-closed 分支断言 band 仍绘制、把手数 0、形状空。真机是否真的生效见真机项。
- [x] daemon 的 fake presenter 仍观察到与今天相同的 placement 调用序列；只有绘制/输入目标改变。
      — `SharedInteraction` 仍逐条转发 `update_slot_drag_handle_for_space` / `update_split_handles_for_space` / `clear_interaction_presentation` / `retain_split_handle_spaces` / `set_cursor`，只是目标改为 `SharedUnderlay`；`cargo test -p spool-daemon` 532 全绿（含所有 `RecordingInteraction` 断言）。
- [x] 旧 overlay 把手测试若不适用，同一提交更新 `.scratch/rust-core-rewrite/test-ledger.toml` 并写明可执行替代 evidence。
      — suite `overlayplacementtests-1` 记录两条被搬走的 identity（`the_pill_keeps_the_previous_per_window_geometry`、`the_panel_frame_is_the_union_of_its_layers`）与新的 `underlay::the_pill_keeps_the_previous_per_window_geometry` / `underlay::the_panel_frame_is_the_union_of_its_bands`。
- [x] `cargo test -p spool-platform`、`cargo test -p spool-daemon`、`cargo test -p spool-domain` 与 `./scripts/check` 通过。
      — 204 + 91 / 532 / 301，`./scripts/check` exit 0。见 `evidence-05.json`。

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

## Answer（实现记录）

### 绘制 → 输入对照

| 把手 | 迁移前：画在哪 | 迁移前：怎么收输入 | 迁移后：画在哪 | 迁移后：怎么收输入 | 只能真机证明的部分 |
| --- | --- | --- | --- | --- | --- |
| Slot Drag Handle | `OverlayWindow.slot_layer`（Floating overlay，窗口之上） | 同一 overlay 的私有 input shape（Floating 窗口号） | `UnderlayPanel.slot_layer`（`BelowNormal(1)` 面板，窗口之下） | Underlay 面板的私有 input shape，矩形 = 当前 Space 的 handle 集合 | 可见像素点击是否真的开始拖动、被窗口盖住时是否真的落到覆盖窗口 |
| Split Handle ×N | `OverlayWindow.splits`（Floating overlay） | 同上 | `UnderlayPanel.split_layers`（按 `SplitHandleKey` 复用） | 同上 | 同上，外加 hover 光标不粘 |
| 拖拽轮廓 / 目标高亮 | Overlay decorations | 无输入 | 不变（Overlay decorations） | 无输入 | — |
| band（focus/drag/splitResize） | Underlay layer | 无输入 | 不变 | 无输入（永不进 shape） | — |
| maximized 边框 | Overlay decoration | 无输入 | 不变（票 04） | 无输入 | — |

### 形状语义

- 形状 = `HandlePlan::input_rects()` 的窗口局部左上并集，**只有** Slot Drag Handle 与 Split Handle；band、decoration 不参与。
- 冻结：mouse down 记下当时的引擎坐标矩形集合，直到 mouse up；期间 placement 变化不缩小形状，面板 frame 变化只重新换算局部坐标（可见把手不会跟着面板滑走）。`set_cursor(Arrow)`（Space 切换 / 暂停）会释放冻结。
- 面板在装好形状之前保持 `ignoresMouseEvents`，避免「先收点击、后装形状」的窗口期吃掉整屏点击；形状安装失败则 `fail_handles`：清空所有把手、面板改为穿透、写 `desktop` Error 诊断，band 继续绘制。
- 被窗口覆盖的判定不再由 shape 单独承担：daemon 只在 `PointerOrigin::Local`（点击真的落在 Spool 窗口上）时才 arm Split Handle / Slot Drag；落到覆盖窗口的点击是 Global，不会 start 手势。这条是确定性可测的部分，真机命中仍需人工确认。

### 已知边界

- 光标仍由 daemon 的 pointer hit test 决定，没有新增「被窗口盖住」的判定分支：盖住时是否还显示 resize 光标（直到窗口真的吃掉事件产生 Global 事件才恢复）由真机项确认观感。
- 系统探针（`spool-system-probe`）的 `verify_underlay_contract` 里 hit test 部分是 WindowServer 回答的，属于真机项；layer 数、形状、resident pause、fail-closed 是确定性 AppKit 读取。
