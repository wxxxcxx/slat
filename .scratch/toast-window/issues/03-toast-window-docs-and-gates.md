# 03: Toast 跨 Space 窗口架构文档收口与全量门禁验收

**需要构建：** 同步更新架构决策记录、领域术语表与真机回归手册，反映 Toast 已升级为独立跨 Space 常驻窗口并解耦 Space 切换触发点；清理已完成 spec 对应的过时 ticket，并执行全量收尾门禁验证与真机验收项登记。

**阻塞于：** 02: Space 切换 Toast 发点解耦（快捷键发起即预发 + 原生切换通知入口即发）

**状态：** ready-for-agent

- [ ] 修订 ADR-0038（更新 Toast Amendment 为独立跨 Space 常驻瞬态窗口），并显式对照说明 ADR-0022 / ADR-0024 / ADR-0028 对 `canJoinAllSpaces` 的否决为何不适用于无状态 Toast
- [ ] 更新 `GLOSSARY.md` 中 Toast、Interaction Overlay、Input Shape 与 Global Pause 词条口径，并通过文档契约守卫检查
- [ ] 更新真机回归手册中 `RM-VISUAL-005`、`RM-VISUAL-006` 判据，补充切 Space 过渡中即见、原生全屏 App 上方可见与 Mission Control 自动隐藏的验收要点，状态登记为 `待人工验收`
- [ ] 归档或清理已完成的旧 Toast ticket 与本轮已完成 ticket，并跑通全量收尾门禁（`./scripts/check`、`cargo test --workspace`、`./scripts/test-fast`、`./scripts/test-contract`、`./scripts/test-e2e`、`./scripts/build`）
