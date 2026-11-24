# 把手窗口常驻，Space 显隐归 macOS

Spool 的 Split Handle 与 Slot Drag Handle 是按 Space 绑定的非激活 overlay（`can_join_all_spaces = false`）。macOS 已经根据窗口的 Space collection affinity 在切换 Space 时隐藏和显示这些窗口；daemon 不需要、也不应该再通过 `orderOut` 模拟同一件事。

决定把「取消手势」和「撤下把手 UI」拆开：

- **取消手势**只清 pointer tracking 状态：Slot Drag state、Split Handle drag、Reconcile Gate、cursor 与 target feedback。`SpaceChanged`、`ApplicationHidden`、`DisplaysChanged` 走这条路径。
- **窗口常驻**：一个 Space 的把手窗口一旦创建，就保留其实例与 Space 绑定。placement 变化只移动既有窗口；`None` 只隐藏该窗口（`orderOut`），不 `take`、不销毁。
- **销毁只在事实消失时发生**：对应容器/边界离开平铺集合、Space 不再 Known，或 daemon 停止（含 Stage Manager 这类全局暂停）。daemon 通过把 **Known Space 集合**交给平台来退休窗口；传空集合表示退休全部。
- **Slot Drag Handle 按 Space 分别持有窗口**（`BTreeMap<SpaceId, window>`），因为它承载的是「某个 Space 中聚焦平铺 Slot」的入口，不能用一个窗口在 Space 之间搬家。

这样切回一个访问过的 Space 时，窗口仍然 ordered-in 且属于该 Space，macOS 在 Space 激活时直接显示，无需等待下一次 reconcile。

选择「常驻 + macOS 管理显隐」而不是「每次 reconcile 重建」，是因为重建窗口在 Space 切换的同一帧无法保证完成：`SpaceChanged` 到 handler 处理之间存在可观察的空白期，而窗口创建、pill layer 与 tracking area 的建立都需要时间。选择在 daemon 里按 Known Space 集合退休窗口，而不是按 Visible Space 集合，是因为后者会在切 Space 时销毁刚离开的 Space 的把手，正是本决策要消除的行为。

## 考虑过的方案

- **保持 Space 事件 `orderOut`，但切回时提前创建**：否决。仍然把「可见性」交给 daemon 猜测，无法消除切换时的空白期；也保留了两套显隐真值。
- **让所有把手成为 `canJoinAllSpaces` 全局浮层**：否决。会跨 Space 显示并错位，违背 ADR-0022 的 per-Space 归属；引擎仍需按 Space 移动同一个窗口。
- **保持单个 Slot Drag Handle 窗口，靠 reconcile 移动**：否决。单个窗口绑定在创建时所在的 Space，移动到别的 Space 的几何只会让把手出现在错误的桌面或不可见。
- **把 `retain_split_handle_spaces` 继续按 Visible Space 调用，只是改成不 `orderOut`**：否决。名字与调用点会继续暗示「可见性由 daemon 的集合决定」；必须改成按 Known Space 退休，才能让销毁与显隐各自有唯一语义。
- **在 shutdown 时依赖进程退出回收窗口**：否决。RPC `.quit` 与信号路径都显式调用 `shutdown()`；保留显式退休让确定性测试能观察到窗口生命周期，也让 Stage Manager 暂停可以复用同一条路径。

## 后果

- `InteractionPresenting` 增加按 Space 的 Slot Drag Handle 更新入口；`retain_split_handle_spaces` 的语义变为「销毁不在集合内的窗口」，调用方传 Known Space 集合。
- Space 切换、应用隐藏不再产生窗口 `orderOut`/`take`；确定性测试可以断言这些事件缺席。
- 切回访问过的 Space 时把手立即可见；placement 在不可见期间的陈旧由下一次 reconcile 更新。
- 每个访问过的 Known Space 保留其把手窗口；Known Space 数量有界，窗口不再随切换次数增长。

## 阶段 1 全屏 overlay 的修订（2026-11-24）

`.scratch/overlay-composition/spec.md` 的 D3 把「每个把手一个窗口」换成「每个 Space 一个常驻 Floating
overlay」。在该形态下本 ADR 的「全局暂停也销毁窗口」被取代：

- 全局暂停、tiling off 与 Stage Manager 暂停不再销毁 overlay。
  `InteractionPresenting::clear_interaction_presentation` 清空所有 layer 与 input
  shape，窗口保持 ordered-in；恢复时复用同一个窗口。
- `retain_split_handle_spaces(空集合)` 只用于 Known Space 集合收缩与 daemon 停止。
- 「窗口常驻 + macOS 管显隐、按 Known Space 退休」的结论不变。
