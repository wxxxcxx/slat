# 把手窗口常驻，Space 显隐交给 macOS

> **Status:** `ready-for-agent`

> 决策来源：ADR-0022「Split Handle 是 Visible Space 的附属呈现」、ADR-0028「把手窗口常驻，Space 显隐归 macOS」。相关规格：[`space-handles`](../space-handles/spec.md)、[`drag-to-slot`](../drag-to-slot/spec.md)。

## 问题陈述

owner 观察到：把手移出 Space 时消失，移入后要等一段时间才出现。期望是「不应该销毁和重建，应该自然由 macOS 管理」。

现状把两件不同的事绑在同一个调用里：

1. **取消手势**（停止 pointer tracking、复位 cursor、释放 Gate、清目标反馈）。
2. **撤下把手 UI**（`orderOut`，Slot Drag Handle 还会被 `take` 掉）。

`SpaceChanged` / `ApplicationHidden` 走 `cancel_all_pointer_interactions()`（或可见 Space 收敛路径），后者顺带调用 `update_slot_drag_handle(None)` 与 `retain_split_handle_spaces(&BTreeSet::new())`。Slot Drag Handle 的 `None` 分支是 `take()` + `orderOut`，即销毁窗口；Split Handle 被 `orderOut`。于是：

- 离开 Space 时窗口被销毁或收起；
- 切回 Space 时没有窗口可显示，必须等下一次 reconcile 重新创建/`orderFront`，这就是观察到的延迟与重建。

另外 Slot Drag Handle 在生产实现里是**单例**窗口，而它承载的是「某个 Space 的聚焦平铺 Slot」。同一个窗口在不同 Space 之间移动布局没有意义，也不符合「每个 Space 有自己的把手」的模型。

## 解决方案

把手窗口是**按 Space 常驻的 overlay**，其 Space 显隐由 macOS 通过窗口自身的 collection affinity 管理。

- Split Handle 与 Slot Drag Handle 都是 Spool-owned、非激活的 overlay 窗口，`can_join_all_spaces = false`，保持 transient 单 Space affinity。窗口**一旦为某个 Space 创建，就常驻该 Space**。
- **取消不等于销毁**：Space 切换、应用隐藏、显示器变化、焦点变化只取消手势状态（Slot Drag state、Split Handle drag、Gate、cursor、target feedback），不 `orderOut`、不 `take`、不删除窗口记录。
- 窗口只在三种情况下变化：
  1. **placement 变化** → 复用既有窗口，移动 frame 并更新 pill/tracking area；
  2. **对应的容器/窗口不再存在**（离开平铺集合、边界消失）或 **Space 不再 Known** → 销毁该窗口；
  3. **daemon 停止**（或进入 Stage Manager 这类全局暂停模式）→ 销毁全部把手窗口。
- 切回一个此前访问过的 Space 时，把手窗口仍然 ordered-in 且 bound 到该 Space，因此 macOS 在 Space 激活的同一帧把它显示出来，不依赖下一次 reconcile。
- placement 仍是唯一几何真值：窗口常驻不引入新的布局状态；reconcile 只更新既有窗口。

### Slot Drag Handle 改为按 Space 的窗口映射

`SystemInteraction` 用 `BTreeMap<SpaceId, SlotDragHandleWindow>` 取代单个 `Option<SlotDragHandleWindow>`：

- `update_slot_drag_handle_for_space(space, Some(placement))` 创建或复用该 Space 的窗口；placement 未变且窗口可见时直接返回。
- `update_slot_drag_handle_for_space(space, None)` 只 `orderOut` 该 Space 的窗口，保留实例。
- 其他 Space 的窗口不受影响。每个 Space 的把手在其 Space 内由 macOS 显示/隐藏。

### Split Handle

Split Handle 已经按 `(Space, split, boundary)` 存在映射里，但每次 `update_split_handles_for_space` 会先把该 Space 的所有窗口 `orderOut` 再 `orderFront`。新模型下：

- 去掉这段无条件 `orderOut`；只为新增 placement 创建窗口，为既有 placement 移动窗口，为消失的 placement 删除窗口。
- `retain_split_handle_spaces` 的语义从「把不在可见集合里的窗口藏起来」改为「把不在传入集合里的窗口**销毁**」。调用方传 **Known Space 集合**（而不是 Visible Space 集合），所以切 Space 不会销毁任何窗口；空集合用于 daemon 停止与 Stage Manager 暂停。
- 传入空 placements 仍表示该 Space 的边界全部消失，平台删除对应窗口——这是「容器不再存在」的销毁路径。

## 用户故事

1. 作为在 Space 之间切换的用户，我想让把手随 Space 自然显示/隐藏，以便不看到销毁重建的空白窗口。
2. 作为切回原 Space 的用户，我想让该 Space 的把手立即可见，以便不用等下一轮对账。
3. 作为在 Space A 拖动把手时切到 B 的用户，我想让手势立即中止，以便 B 不继承拖动状态。
4. 作为只把焦点移到浮窗的用户，我想让当前 Space 的 Slot Drag Handle 隐藏，以便它只表达可拖动的平铺焦点。
5. 作为关闭/移动窗口的用户，我想让失去边界的 Split Handle 被销毁，以便不残留不可命中的窗口。
6. 作为退出 daemon 的用户，我想让所有 Spool-owned 把手窗口被销毁，以便不留下孤儿 overlay。
7. 作为维护者，我想让「取消手势」与「销毁 UI」是两个独立动作，以便未来事件路径不会再次误删窗口。

## 实现决策

- **不新增领域类型**：`SlotDragHandlePlacement` 已经携带 `space_id`；trait 只新增按 Space 的更新入口 `update_slot_drag_handle_for_space(space, Option<placement>)`，默认实现委托给旧方法，保持其他 presenter 兼容。
- **显隐所有权**：Space 显隐由窗口的 `can_join_all_spaces = false` + macOS Space affinity 决定；daemon 不再在 Space 事件中 `orderOut`。`orderOut` 只用于「该 Space 当前没有可呈现的 placement」和销毁前。
- **销毁点收敛**：`retain_split_handle_spaces(known_spaces)` 是唯一的批量销毁入口（平台实现同时清理 Split Handle 与 Slot Drag Handle）；daemon 停止与 Stage Manager 暂停传空集合。
- **不改变几何与外观**：不改 `spool-domain::presentation` 的尺寸、颜色、window level 或 collection behavior 常量；本规格只改变窗口生命周期。
- **重入安全**：窗口常驻后，`update_*` 对未变化的 placement 是幂等 no-op，避免每次 reconcile 都重新 `setFrame` 造成闪烁。

## 测试决策

- 在 `EngineHost` + `RecordingInteraction` seam 上记录「按 Space 的 Slot Drag 窗口身份」：同一个 Space 多次更新必须复用同一身份；`None` 记录为 hide 而不是 destroy。
- `SpaceChanged` / `ApplicationHidden` / `DisplaysChanged` 之后断言：没有 hide/destroy 事件，slot drag 状态已清，feedback 已清，Gate 已释放，cursor 回到 Arrow。
- A→B→A 之后断言 A 的 Slot Drag 窗口身份不变，且没有 destroy 事件。
- placement 改变（同一 Space 内焦点转移）后断言仍是同一窗口身份，只有 placement 更新。
- 容器消失（Window Chain 缩短/清空）后断言该 Space 收到空 placements，平台据此删除窗口。
- `shutdown()` 断言传入空 Known Space 集合，销毁全部把手窗口。
- 真机 Space 切换的人眼可见性不由 fake 冒充；在报告与 ticket 中标记 `待人工验收`。

## 不在范围内

- 改变把手的外观、尺寸、命中区域、层级或 collection behavior 常量。
- 改变 Split Handle 的比例语义或 Slot Drag 的交换语义。
- 为把手引入新的持久化状态、IPC 或配置。
- 优化首次访问一个从未显示过的 Space 时的窗口创建延迟（首次创建仍发生在该 Space 首次可见时）。
