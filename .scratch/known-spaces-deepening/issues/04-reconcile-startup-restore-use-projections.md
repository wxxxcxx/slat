# 04: Reconcile、Startup 与 Restore 使用只读 projection

Status: ready-for-agent

Blocked by: 03 - 跨 Space Container 操作与身份定位

Requires: none

**需要构建：** member reconcile、布局准备、startup、shutdown 与 restore 通过 KnownSpaces 的只读 projection 和 typed 行为操作访问 Known Space。窗口移除、插入、Space 创建和 Layout Memory 清理不再越过 seam 直接修改内部状态。

- [ ] Known Space 读取返回不可变 projection，布局计算、tree payload 与 restore 可读取所需事实但不能修改内部 Tree/Focus/Layout Memory。
- [ ] member reconcile 通过行为操作插入、移除和跨 Space 同步窗口。
- [ ] startup、retile、shutdown 与 orphan rescue 使用 KnownSpaces 创建 Space、读取成员和清理布局记忆。
- [ ] 窗口关闭或离开 Space 时从所有 Known Space 的 Tree、Floating Layer、Focus、`user_floating` 与 Layout Memory 中一致清理。
- [ ] 窗口跨 Space 迁移后，源和目标的成员查询与 Layout Memory 都保持正确。
- [ ] Manual Reconcile 不清空无关 Known Space 的 Layout Memory。
- [ ] 现有 Space lifecycle、启动、恢复与局部对账行为不回归；测试只通过 projection 和行为 outcome 观察结果。

