# 05: 移动容器到 Space

**需要构建：** Focused Tiling 子树或 Floating Container 可以整体迁移到另一个 Known Space，默认不跟随，并准确报告平台与几何结果。

Blocked by: 02 查看容器树并交换容器；03 切换 Focus Display 的 Space

Requires: active_multi_space, window_space_write

Status: claimed

- [ ] Tiling split 子树整体迁移；Floating Container 保持浮动。
- [ ] 目标 Space 为空或非空时正确接纳，不 Retile。
- [ ] 未访问目标 Space 建立空树；不可见 Space 不写布局。
- [ ] 全部叶窗口 membership 读回目标后才提交模型。
- [ ] `moved`、`noop`、`unsupported`、`failed`、`partial`、`movedFollowFailed` 与 `movedGeometryFailed` 语义准确。
- [ ] partial 立即执行全局成员协调；follow 失败恢复源 Space。

## Answer

实现已由 `moveContainerToSpace` 的真实 daemon 路径与 `RM-SPACE-002` 多窗口闭环覆盖：focused Tiling split 的叶子窗口作为一个平台 batch 提交，只有全部 membership 读回目标 Space 后才提交 Engine；非空目标树保留既存 leaf，把完整 incoming split 作为 50/50 sibling 接纳而不 Retile，默认 `follow=false`，源树按完整根移除回退到 `none`，恢复阶段将同一 split 整体移回源树并恢复目标 leaf。`RM-SPACE-002` 的 Windows membership/helper 记录与 `scripts/real-machine-regression` 注册值更新为“两窗口 Container Space move and restore”，不再把单窗口 helper 语义作为完成证据。

真机 run ID、membership/tree 证据和 cleanup 结果 pending orchestration；orchestrator 合并且串行执行 `./scripts/real-machine-regression run --case RM-SPACE-002 --json` 后再关闭本票。当前不置 `resolved`，也不把 deterministic tests 写成真机 PASS。
