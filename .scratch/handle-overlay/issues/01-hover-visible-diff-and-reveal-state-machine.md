# 01: hover 判定与命中区域——可见差集纯函数与显现状态机

Status: ready-for-human（真机项待人工验收；本票不迁移绘制，可与 02/03 合并验收）
Blocked by: none
Requires: none

Type: task

**需要构建：** 用户把鼠标移到一个未被其它窗口盖住的聚焦平铺 Slot 顶部区域时，Slot Drag Handle 在约 80ms 后显现；指针离开后约 150ms 隐藏；把手被其它窗口完全盖住时不显现（不管鼠标是否在那块区域上）；快速划过不闪烁。此票交付差集计算、显现状态机与可见区域数据通路（02 的绘制迁移与 03 的样式消费它们）。

## 要做的

1. **可见差集纯函数（`spool-domain`）**
   - 新纯函数：输入把手 hit rect + 按 z 序（前到后）排列的窗口 rect 列表，输出可见子矩形集合（hit rect 减去所有更高 z 序相交窗口 rect）。与 `window_hit_test_order`（`crates/spool-domain/src/ports.rs:248`）同一 CG bounds 口径，不引入第二套窗口几何真值。
   - 差集为空是合法输出（把手在当前布局下不可 hover），不是错误。
   - 表驱动确定性测试：无遮挡、部分遮挡（角/边/横穿）、完全遮挡、重叠多窗口、空窗口列表、退化矩形。
2. **重算触发（`spool-daemon`）**
   - placement 变化、窗口栈变化（appear/disappear/move 事件）、layout pass 完成时重算差集；不轮询。重算失败（枚举不可读）按仓库规则计入失败/给诊断，不静默保留旧差集。
   - 差集结果随 placement 一起下发（现有 `update_slot_drag_handle_for_space` 通路或其扩展），作为 02 的 input shape 与显现判定的唯一输入。
3. **显现状态机（`spool-daemon`，纯逻辑可测）**
   - 输入：指针位置 ∈ 可见差集事件流；输出：hidden / entering / visible / exiting。
   - `enter_delay` 与 `exit_delay` 来自 `InteractionPresentationSpec` 新常量（基准 80ms / 150ms，退出滞后于进入）；值本身可在票内调整，但必须落在 presentation 单一来源。
   - 手势进行中冻结显现；`clear_interaction_presentation` 复位为 hidden（Space 切换、pause、tiling off）。
   - 状态机按事件时间可测（注入时钟），覆盖：快速进出（不闪烁）、enter 超时前离开、exit 期间再次进入、手势开始/取消、差集由空变非空。
4. **`PointerOrigin::Local` 门与 arm 行为不回退**：显现把手上 `begin_slot_drag_at` 仍要求 Local（Floating 面板点击天然 Local）；差集空时的行为与今天 #123 场景对齐（无可点像素），验收只要求状态机不显现，不新增 arm 分支。

## 验收

- [x] 差集纯函数在 `spool-domain`，表驱动测试覆盖上述遮挡形态；空差集为一等输出。
- [x] 显现状态机在 daemon 侧、时钟可注入，防抖常量来自 presentation spec；全部状态迁移有确定性测试。
- [x] 重算触发点接入 placement/窗口栈/layout pass 事件；枚举失败有诊断路径，不静默。
- [x] 不改绘制（把手留在 Underlay 显示旧样式直到 02/03 落地）、不改 Split Handle 行为。
- [x] `cargo test -p spool-domain`、`cargo test -p spool-daemon`、`./scripts/check` 通过。
- [ ] 待人工验收：真机上 hover 显现/隐藏时序自然、快速划过不闪烁；完全被盖时把手不出现（本票若先于 02 合并，可与 02/03 合并验收）。

## Comments

## Answer

- 落地：`visible_rect_difference` 纯函数进 `spool-domain/src/slot_drag.rs`（与 `window_hit_test_order` 同一 CG bounds 口径，`Rect::intersects` 是它唯一的新几何原语）；`enter_delay`/`exit_delay`（80ms/150ms）作为 `SLOT_DRAG_HANDLE_ENTER_DELAY`/`SLOT_DRAG_HANDLE_EXIT_DELAY` 进 `presentation.rs`；daemon 侧显现状态机与差集缓存在 `engine_host/hover.rs`（纯逻辑、注入时钟），重算触发走 placement 身份比对 + 窗口栈事实/会话窗口集/layout pass 的 dirty 标记，`on_tick` 边界消费；差集随 `SlotDragHandlePlacement.visible_rects` 走既有 `update_slot_drag_handle_for_space` 通路下发（02 的 input shape 与 hover 判定的唯一输入）。
- 判定口径：`occludes_slot_handle`——Normal 层一律遮挡（含 Spool 自己的替身）；Desktop 层不遮挡；高于 Normal 的层只遮挡外部进程窗口（Spool 自己的 Floating 载体是透明画板，不算遮挡）。
- 不变量保持：绘制仍在 Underlay（本票不迁移）；`PointerOrigin::Local` 门与 arm 行为未动；Split Handle 未动；手势期间机器冻结，`clear_interaction_presentation` 的三处调用点（tiling-off、Stage Manager、refresh_visible_split_handles 的 tiling-off 分支）与 Space 切换的 hide 路径都复位为 hidden。
- 证据：`cargo test -p spool-domain` 361 通过（新增差集表驱动测试 + `Rect::intersects` 测试）；`cargo test -p spool-daemon` 677 通过（新增 hover 状态机 15 例 + 集成 7 例）；`cargo test --workspace` 全绿；`swift test` 15 通过；`./scripts/check`、`test-fast`、`test-contract`、`test-e2e`、`./scripts/build` 全部通过。
- 待人工验收：真机 hover 时序观感与完全遮挡不显现（与 02/03 合并验收）。
