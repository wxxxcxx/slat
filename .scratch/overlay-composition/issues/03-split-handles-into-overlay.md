# 03: Split Handle 迁入 overlay 并使用并集 input shape

Status: ready-for-agent
Blocked by: 02 — 每 Space 一个 Floating 全屏 overlay，迁移 Slot Drag Handle；以及外部前置 EXT（`.scratch/backdrop-states/issues/02–04` 合入集成分支）
Requires: none

**需要构建：** 一个 Space 的所有 Split Handle pill 都画在同一个 overlay 里；input shape 是 Slot Drag Handle 与全部 Split Handle 矩形的并集。拖动任意边界仍按现有语义调整一次比例；边界消失时只移除一个 layer，不再创建或销毁 NSWindow。屏幕其余区域的点击继续穿透。

- [ ] 一个 Space 的 Split Handle 全部是 overlay 内的 `CALayer`，不再有每 handle 的 `NSPanel`；布局变化只增删/移动 layer。
- [ ] pill 的几何与今天一致：厚度、最大长度、长度比例、圆角与 alpha；横向/纵向边界的 pill 方向正确；位置由同一份 `SplitHandlePlacement` 算出。
- [ ] input shape 恰好等于 `union(Slot Drag Handle 矩形, 该 Space 全部 Split Handle 矩形)`，且是**静态并集**（不随指针位置动态开关）；没有可交互把手时为空；永不包含拖动轮廓、最大化边框或焦点底板（D6）。
- [ ] 更新 Split Handle placements 或 Slot Drag Handle 都会重算同一 Space 的 shape；其他 Space 的 shape 不变；新增/删除边界在同一趟内扩缩 shape，不留下过期矩形。
- [ ] 命中路由：在把手矩形内 mouse down 仍开始同一个 `SplitHandleDrag`（沿用现有全局 pointer 路径）；拖动可离开把手并跨越屏幕，mouse up 正常结束；拖动期间 shape 保持开始时的并集，不因指针离开把手而缩小或清空（D5）；矩形外点击穿透，不产生拖动。
- [ ] cursor 在把手上显示对应的横向/纵向 resize，离开后恢复 arrow；first-mouse 语义保持，点击不抢走下面 app 的键盘焦点；Space 切换或拖动取消后 cursor 不粘住。
- [ ] 删除边界只移除对应 layer；Space 退休时整窗销毁；空 Space 或仅浮窗 Space 没有 handle，shape 为空。
- [ ] 诊断与 system probe 更新为「每 Space 一个 overlay + layer 数 + shape 矩形」；原来按窗口验证 Split Handle 契约的 probe 改写成对 overlay 的验证；若测试被删除、合并或改名，同一提交更新 `.scratch/rust-core-rewrite/test-ledger.toml`。
- [ ] 未迁入的对象（拖动轮廓、最大化边框、焦点底板）继续按旧路径工作，不出现重复绘制。

**测试范围：** `cargo test -p spool-domain`（placement 与 presentation 默认值）；`cargo test -p spool-daemon`（fake presenter 的 placements 与拖动状态）；`cargo test -p spool-platform`（并集形状、layer 属性、overlay 诊断）；`./scripts/check`。

**不做什么：** 不改 pill 的视觉规格；不改 Split Handle 的领域拖动/取消语义；不改 daemon 与 domain 的公开接口；不迁移拖动轮廓、最大化边框或焦点底板；不新增 cursor 系统；不做阶段 2 的 B 层合并。
