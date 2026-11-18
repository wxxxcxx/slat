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

真机 `RM-SPACE-002` 已在 run `20261118T133210-7359` PASS，duration `11.532s`：两个 split 窗口 `147832,147833`（anchor `147834`）从 source Space #1 进入 target Space #1397，目标既存 anchor 保持不变，incoming split 以 `noRetile` 插入；默认 `follow=false`、源焦点 `none`，恢复后 membership 与树结构正确，最终 cleanup 无残留。证据边界为当前 macOS 27.0.1 双显示器、各 2 个普通 Space 的机器。当前不置 `resolved`，由 orchestrator 最终复审后关闭。

最终 manifest 快照：runtime code commit `6be88d691dcd9b7bac153134043f940b4d6250ce`；`RM-SPACE-002` run `20261118T133210-7359` duration `11.532s`、window IDs `147832,147833`；`RM-DISPLAY-003` run `20261118T133302-7558` duration `15.095s`、window IDs `147874`；full core suite run `20261118T133440-7980` 为 16/16 PASS（core 内 Space `148131,148132` / `11.145s`，Display `148170` / `14.656s`）。
