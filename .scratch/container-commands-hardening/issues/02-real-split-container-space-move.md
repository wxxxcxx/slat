# 02: 真实迁移 Tiling split 子树到另一个 Space

**需要构建：** 两个窗口组成的 Tiling split 通过真实 daemon 一次性移动到目标 Space，再整体恢复，证明多窗口 Batch 在私有平台 bridge 上成立。

Blocked by: 01 — 隔离 WindowServer bridge 并保留精确移动结果

Requires: macos-27, accessibility, active_multi_space, window_space_write

Status: ready-for-agent

- [ ] 真实 probe 聚焦 split 根容器并只发送一次 `moveContainerToSpace`。
- [ ] 两个叶子窗口的 membership 都进入目标 Space，并从源 Space 移除。
- [ ] 目标树接纳完整子树且不 Retile；源树焦点按 spec 回退。
- [ ] 默认 `follow=false` 时 daemon 仍停留在源 Space。
- [ ] helper 恢复后两侧 membership 和树结构正确。
- [ ] Ticket 05 的 Answer 记录当前 run ID 与证据边界。
