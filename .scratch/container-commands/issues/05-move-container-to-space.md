# 05: 移动容器到 Space

**需要构建：** Focused Tiling 子树或 Floating Container 可以整体迁移到另一个 Known Space，默认不跟随，并准确报告平台与几何结果。

Blocked by: 02 查看容器树并交换容器；03 切换 Focus Display 的 Space

Evidence: .scratch/container-commands-hardening/evidence.json
Requires: active_multi_space, window_space_write

Status: resolved

- [x] Tiling split 子树整体迁移；Floating Container 保持浮动。
- [x] 目标 Space 为空或非空时正确接纳，不 Retile。
- [x] 未访问目标 Space 建立空树；不可见 Space 不写布局。
- [x] 全部叶窗口 membership 读回目标后才提交模型。
- [x] `moved`、`noop`、`unsupported`、`failed`、`partial`、`movedFollowFailed` 与 `movedGeometryFailed` 语义准确。
- [x] partial 立即执行全局成员协调；follow 失败恢复源 Space。

## Answer

实现已由 `moveContainerToSpace` 的真实 daemon 路径与 `RM-SPACE-002` 多窗口闭环覆盖：focused Tiling split 的叶子窗口作为一个平台 batch 提交，只有全部 membership 读回目标 Space 后才提交 Engine；非空目标树保留既存 leaf，把完整 incoming split 作为 50/50 sibling 接纳而不 Retile，默认 `follow=false`，源树按完整根移除回退到 `none`，恢复阶段将同一 split 整体移回源树并恢复目标 leaf。`RM-SPACE-002` 的 Windows membership/helper 记录与 `scripts/real-machine-regression` 注册值更新为“两窗口 Container Space move and restore”，不再把单窗口 helper 语义作为完成证据。

真机 `RM-SPACE-002` 已在 run `20261118T151141-55126` PASS，duration `11.667s`：两个 split 窗口 `150318,150319`（anchor `150320`）从 source Space #1 进入 target Space #1397，目标既存 anchor 保持不变，incoming split 以 `noRetile` 插入；默认 `follow=false`、源焦点 `none`，恢复后 membership 与树结构正确，最终 cleanup 无残留。证据边界为当前 macOS 27.0.1 双显示器、各 2 个普通 Space 的机器。最终双轴复审无高/中问题，本票关闭为 `resolved`。

最终 manifest 快照：runtime code commit `06bfd33a617e3a4fc9ac53ac2a12163679da84f4`；`RM-SPACE-002` run `20261118T151141-55126` duration `11.667s`、window IDs `150318,150319`；`RM-DISPLAY-003` run `20261118T151154-55192` duration `15.312s`、window IDs `150340`；full core suite run `20261118T151323-55528` 为 16/16 PASS（core 内 Space `150599,150600` / `11.138s`，Display `150638` / `15.158s`）。
- `./scripts/real-machine-regression run --case RM-SPACE-002 --json`：PASS，run ID `20261118T151141-55126`，duration `11.667s`，window IDs `150318,150319`。

- Profile：`active_multi_space` PASS；`window_space_write` PASS。
