# 06: 后台不可见 Space 收敛至统一入口、废弃代码清理与全量验证

Status: ready-for-human
Blocked by: 01, 02, 03, 04, 05
Requires: macos-27, gui-session, accessibility, screen-recording, skylight, multi-space

**需要构建：** 将后台不可见 Space 的预排版（`bg_layout`）收敛进唯一布局入口（仅通过 `SpaceVisibility::Hidden` 在最底层跳过替身飞行、直接写终态），清理全仓残留的 `PassOrigin` 废弃枚举与旧入口包装函数，同步更新相关架构文档/ADR，并执行全量确定性测试与 `./scripts/check` 护栏收尾。

## 期望行为

- **后台不可见 Space 收敛**：
  - 后台 `UserDesktop` Space 预排版不再单独绕开统一入口拼装 `InstantPresentation` + `apply_settled_layout_with_transitions`，而是复用同一布局入口并传入 `SpaceVisibility::Hidden`（保持 off-Space `Reach::OffSpace` 写入、零动画、不切 Space、不抢焦点、不修改前台 `current_space()`）。
- **彻底清理废弃抽象**：
  - 删除已无用处的 `PassOrigin`（若仅剩诊断日志用途则简化为纯诊断标签或移除，不再参与任何动画/路由逻辑）；
  - 删除多余的旧布局入口包装函数，确保全仓除「浮动窗单窗移动/缩放」和「全屏前单窗 reveal」外，不存在任何绕开唯一布局入口的排版写窗路径。
- **文档与 ADR 同步**：
  - 更新过时的 ADR / 架构文档中关于 `PassOrigin` 动画白名单、Maximize 独立两阶段落盘及多入口矩阵的说明，与新的唯一布局管线一致。
- **全量确定性门禁**：
  - 在最终代码树上运行完整确定性验证套件与结构护栏。

## 不做什么

- 不为后台不可见 Space 启用 AppKit 替身动画。
- 不修改 `AGENTS.md` 中关于 Spec 和 Ticket 的章节。
- 不在本票自动运行真机回归；真机项保持 `待人工验收`。

## 验收标准

- [x] 后台不可见 Space 预排版通过唯一布局入口的 `SpaceVisibility::Hidden` 路径运行，确定性测试确认其零动画、不干扰前台 Space 与焦点、off-Space 写窗与 `present_on_space` 行为保持正常。
- [x] 全仓审查确认无残留的 `PassOrigin` 动画白名单逻辑，无多余并行布局入口。
- [x] 相关架构文档与 ADR 已同步更新，反映唯一布局入口、EUI 纠偏 / 替身动画 / 不可见瞬切模型及 Maximize 挤出/缩回机制。
- [x] 完整确定性套件与护栏全绿：`cargo test --workspace`、`swift test --package-path .`、`./scripts/check`、`./scripts/test-fast`、`./scripts/test-contract`、`./scripts/test-e2e`、`./scripts/build`。
- [ ] 真机回归受影响项登记完整（覆盖布局写入、切换浮动、新窗口出现、拖拽释放、Maximize 进出与多 Space 后台预排，`待人工验收`）。
