# 05: Daemon 容器迁移与焦点语义

**需要构建：** 把容器交换、跨 Space/显示器迁移、follow/no-follow、目标树接纳和 source/destination 布局接入 EngineHost。

Status: resolved

- [x] Tiling split 容器整棵迁移；Floating Container 保持浮动。
- [x] 未访问目标 Space 创建空树，不可见目标不写几何。
- [x] 默认焦点留在源端；`follow` 才切换并激活目标。
- [x] 全成功后才提交源/目标树 mutation。
- [x] partial 置脏并进入全局成员对账，不自动反向迁移。
- [x] floating geometry settling 的 admission 与现有 busy 语义一致。

## Answer

- Tiling split 整棵迁移；Floating Container 保存到目标 Space 的 Floating Layer，不进入树。
- 未初始化目标 Space 按需建树；默认不跟随，`follow` 才切换并激活目标。
- 平台完整成功后才提交模型；partial 置 `SpaceChanged` dirty；floating geometry settling 仍走既有 RPC busy 语义。

Review fix: full membership move 先以 no-follow 提交；follow 失败时 Engine 留在源 Space。partial 分支立即建立目标树并执行 Global Membership Reconcile。hidden Space 的 Floating Layer 参与清理和重插保护；浮动焦点按 Space 记忆；跨屏浮动中心位置按 visibleFrame 比例映射。
