# 03: 跨 Space Container 操作与身份定位

Status: ready-for-agent

Blocked by: 02 - Engine 命令路径写入 KnownSpaces

Requires: none

**需要构建：** Tiling Container 子树与 Floating Container 可以跨 Known Space 原子迁移。KnownSpaces 统一维护 ContainerID 到 Space 的定位与允许规则；失败时源和目标保持不变，不出现半迁移、幽灵成员或错误焦点。

- [ ] KnownSpaces 唯一提供 ContainerID 到 Known Space 的定位，调用方不再扫描多棵树猜测归属。
- [ ] Tiling Container 跨 Space 迁移保留整棵子树、比例、ContainerID 与焦点语义。
- [ ] Floating Container 跨 Space 迁移保留窗口身份、浮动状态、顺序/MRU 与焦点记忆。
- [ ] 目标 Known Space 不存在时返回明确 rejection；调用方必须显式创建后再迁移。
- [ ] 验证与 staging 在 KnownSpaces implementation 内完成；任意失败不改变源或目标状态。
- [ ] 跨 Space 操作返回 typed outcome，可区分成功、not found、cross-tree unsupported 与其它 rejection。
- [ ] Layout Memory 在迁移后清理源与目标中可能过期的窗口事实。
- [ ] 测试通过公开行为 interface 覆盖双向迁移、失败回滚、ContainerID 查询与焦点恢复。

