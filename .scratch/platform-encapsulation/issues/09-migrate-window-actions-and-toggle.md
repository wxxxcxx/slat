# 09: 绞杀迁移——窗口/应用动作与 Toggle 开关

Status: ready-for-agent
Blocked by: 07, 08
Requires: none

**需要构建：** 将 `CloseWindow`、`QuitApp`、`Fullscreen`、`Minimize`、`Toggle`（启用/暂停平铺）命令决策与拒绝提示回执迁入核心纯状态机，把平台回退链（如 minimize 属性→按按钮回退、全屏回退）与 Toggle-off 原帧还原收归平台层，删除残留旧命令路由与已废弃端口泄漏字段。

- [ ] 核心状态机接管 `CloseWindow`、`QuitApp`（含受保护应用拒绝）、`Fullscreen`（进/出/切换）、`Minimize` 与 `Toggle` 命令，输出对应语义 effect（含拒绝提示所需的 `CommandOutcome` / `Notify`）。
- [ ] 平台层承接 `Minimize` / `Fullscreen` 的回退链路编排，以及 `Toggle` 关闭平铺时的全量原帧还原与代理窗解除代理，核心不感知任何回退重试细节。
- [ ] 清理已无调用方的旧命令路由与旧端口写入机制/回退泄漏接口（`Reach`、`clamping`、`axes`、`press_minimize_button` 暴露等不再向上穿透到核心）。
- [ ] 新增核心纯函数测试覆盖全部窗口/应用动作、Toggle 往返与拒绝回执；既有 `slat-testkit` 与 `./scripts/test-e2e`（CLI/UDS + App）全绿。
- [ ] 真机回归：关闭窗口、退出应用、全屏切换、最小化回退、Toggle 开关与拒绝 toast 行为无回归（`待人工验收`）。
