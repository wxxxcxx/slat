# 05: overlay 生命周期、Space 切换与形状不变量

Status: ready-for-agent
Blocked by: 03 — Split Handle 迁入 overlay 并使用并集 input shape；04 — 拖动轮廓与最大化边框迁入 T 层；以及外部前置 EXT（`.scratch/backdrop-states/issues/02–04` 合入集成分支）
Requires: none

**需要构建：** 用户切到 Space B 再切回 A 时，A 的把手仍在原位置、仍可点击，非把手区域仍然穿透；暂停平铺或 Stage Manager 暂停时不残留可交互的 overlay；只有 Space 不再 Known 或 daemon 停止时才销毁 overlay。任何一趟布局都不会把上一次的更大 shape 留在屏幕上。常驻模型的内存代价被写进验收，实际占用可从诊断/日志观测。

- [ ] 每次更新 placements / Slot Drag Handle 的呈现 pass 都从同一趟布局的可交互矩形重算 shape；调试断言或测试拒绝「shape 含有多余矩形」或「shape 大于当前 handle 并集」。shape 是静态并集，不随指针位置动态开关（D6）。
- [ ] 拖动期间 shape 保持拖动开始时的并集，不因指针离开把手而缩小或清空；拖动结束后立即按新布局重算（D5）。
- [ ] A→B→A：overlay 常驻，不被 `orderOut` 或销毁；切回 A 后内容与 shape 直接复用，不等待重建，不出现一帧「整窗吃点击」。
- [ ] Space 变为可见后的第一趟同步立即重算该 Space 的 shape；`SpaceChanged` 事件路径不留下旧 shape 给用户输入。
- [ ] 暂停平铺、tiling off、Stage Manager 暂停：清空 layer 并把 shape 置空，窗口保持 resident、不 `orderOut`（D3）；不存在可点击的 overlay；恢复后按新布局重建内容。
- [ ] 常驻内存验收：每个 Space 的 T overlay 在切 Space、无把手、暂停时都保持 resident；每层/每 Space 估算写入验收（1470×956@2x 约 21 MiB，6K 约 78 MiB；K 个已访问 Space 约为 K 倍），并把实际占用（例如 `footprint` / `vmmap` 采样或 WindowServer surface 统计）暴露到诊断/日志（D3）。
- [ ] 显示器拓扑、owner display 或分辨率变化：overlay `setFrame` 到新 `display.frame` 后立即重算 shape；不沿用旧坐标或旧 scale。
- [ ] 退休路径：Known Space 集合收缩与 daemon 停止销毁对应 overlay 及 shape；重复退休、空集合与切换中的退休都幂等，无泄漏。
- [ ] 全局 pointer monitor 保持 observe-only；cursor 在把手边缘正确切换，离开把手或切 Space 后恢复；shape 外收不到 mouseMoved 不影响 cursor 与点击。
- [ ] 诊断与 system probe 完成契约迁移：per-Space overlay 的 window number、frame、level、collection behavior、可交互 layer 数、纯绘制 layer 数、input shape 矩形与常驻内存估算/实际采样；probe 在把手矩形内与外部各取点验证命中/穿透。
- [ ] 原来验证每-handle 窗口的 probe 与测试被改写或退役；删除、合并或改名测试时同一提交更新 `.scratch/rust-core-rewrite/test-ledger.toml`。
- [ ] 真机 Space 切换与内存实测结果不在本票声称通过；由 06 的 `RM-INPUT-003` 记录。

**测试范围：** `cargo test -p spool-daemon`（A→B→A、暂停、退休、显示变化的 fake presenter 序列）；`cargo test -p spool-domain`（placement 与 presentation）；`cargo test -p spool-platform`（shape 纯函数与 overlay 诊断）；`./scripts/test-fast`；`./scripts/test-contract`；`./scripts/check`。

**不做什么：** 不声称真实 Space 切换、Mission Control、Stage Manager 或人眼视觉通过；不新增 Space 状态或改变 Known/Visible Space 语义；不引入 orderOut 变体（常驻由 D3 固定）；不改焦点底板或阶段 2 的 B 层；不改指针事件消费/重放不变量。
