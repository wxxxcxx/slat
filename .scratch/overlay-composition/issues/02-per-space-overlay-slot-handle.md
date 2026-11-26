# 02: 每 Space 一个 Floating 全屏 overlay，迁移 Slot Drag Handle

Status: ready-for-agent
Blocked by: 01 — 输入形状能力 seam 与窗口局部坐标；以及外部前置 EXT（`.scratch/backdrop-states/issues/02–04` 合入集成分支）
Requires: none

**需要构建：** 每个曾经可见的 Space 有一个常驻的全屏非激活 overlay，先承载 Slot Drag Handle 一个 pill。焦点变化只移动这个 layer；用户点击 pill 时 Spool 仍按现有 pointer 路径开始 Slot Drag，而点击屏幕其余任何位置都穿透到下面的 app。旧的每 Space Slot Drag Handle 窗口消失。

- [ ] 每个 Space 最多一个 resident overlay；frame 取该 Space 唯一 owner display 的 `display.frame`（不是 `visible_frame`）；borderless、nonactivating panel、`Floating`、透明、无阴影、接收 mouse moved，content view 保持与今天一致的 first-mouse 语义。
- [ ] collection behavior 为 `Transient | IgnoresCycle` 且不是 `CanJoinAllSpaces`；若 `InteractionPresentationSpec::default().collection_behavior.ignores_cycle` 仍为 false，按 `.scratch/rm-verify-diagnosis-2026-11-24.md` 记录的已知缺陷在同一提交修正，并补 `spool-domain` 的默认值断言。
- [ ] overlay 只在 Visible Space 路径创建并首次 `orderFrontRegardless`；后台 Space 不建窗；窗口第一次上屏的 Space 决定归属（沿用 `standin-space` 的结论）。首次 orderFront 之前必须先设置形状（空或当前 handle 并集），保证第一帧不会整屏吃掉点击。
- [ ] Slot Drag Handle pill 是 overlay 内的 `CALayer`；位置、尺寸、圆角、alpha 与颜色和今天一致；焦点变化只在同一窗口内移动 layer，不移动或重建窗口。
- [ ] input shape 恰好等于该 Space 当前 Slot Drag Handle 矩形的并集（通常一个），且是**静态并集**：不随指针位置动态开关整窗接收状态；没有 handle 时为空形状；形状内点击不会传给下面的 app，形状外点击穿透；Spool 的全局 pointer monitor 仍然 observe-only 并驱动 Slot Drag（D6）。
- [ ] `update_slot_drag_handle_for_space(space, None)` 清空 shape、隐藏 pill，但保留 overlay；其他 Space 的 overlay 与 shape 完全不受影响。不带 Space 的旧入口在 Supported 路径下隐藏所有 Slot Drag Handle layer，且不销毁任何 overlay。
- [ ] 旧的每 Space Slot Drag Handle `NSWindow` 删除；Split Handle、拖动反馈与焦点底板保持原状，不产生第二套 Slot Drag Handle。
- [ ] 诊断暴露 overlay 的 window number、frame、level、collection behavior、input shape 矩形与 layer 数；system probe 能断言「空形状穿透」与「handle 矩形命中」。
- [ ] 组合根同时持有 B 呈现器与 T 呈现器；`BackdropPresenting` 的面按 presentation spec 解析出的 level 分派，`Floating` 面进入 T，`BelowNormal` 面仍走 B；domain/daemon 调用点不变（D2）。本票只建立 T 呈现器的骨架，不迁移拖动/最大化面。
- [ ] 能力 `Unsupported` 时按 D4 fail closed：不创建 T overlay、记录 `Unsupported` 诊断、daemon 继续运行；不维护第二套 presenter，不做运行时切换。
- [ ] presenter 的确定性调用序列不变：daemon 仍按 Space 更新 Slot Drag Handle，fake presenter 观察到的 placement 与今天一致。

**测试范围：** `cargo test -p spool-platform`（纯函数、窗口属性）；`cargo test -p spool-daemon`（fake presenter 调用序列）；`cargo test -p spool-domain`（修正后的 collection behavior 默认值）；`./scripts/check`。

**不做什么：** 不迁移 Split Handle；不迁移拖动轮廓或最大化边框；不改焦点底板；不改 Slot Drag 的领域语义、落点规则或 cursor 逻辑；不新增 Space 切换重算以外的生命周期；不新增配置；不做能力缺失时的双 presenter。
