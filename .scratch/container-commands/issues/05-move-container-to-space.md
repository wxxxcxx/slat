# 05: 移动容器到 Space

**需要构建：** Focused Tiling 子树或 Floating Container 可以整体迁移到另一个 Known Space，默认不跟随，并准确报告平台与几何结果。

Blocked by: 02 查看容器树并交换容器；03 切换 Focus Display 的 Space

Requires: active_multi_space, window_space_write

Status: ready-for-agent

- [ ] Tiling split 子树整体迁移；Floating Container 保持浮动。
- [ ] 目标 Space 为空或非空时正确接纳，不 Retile。
- [ ] 未访问目标 Space 建立空树；不可见 Space 不写布局。
- [ ] 全部叶窗口 membership 读回目标后才提交模型。
- [ ] `moved`、`noop`、`unsupported`、`failed`、`partial`、`movedFollowFailed` 与 `movedGeometryFailed` 语义准确。
- [ ] partial 立即执行全局成员协调；follow 失败恢复源 Space。
