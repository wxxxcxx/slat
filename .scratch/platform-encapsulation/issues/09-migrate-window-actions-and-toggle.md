# 09: 绞杀迁移——窗口/应用动作与 Toggle 开关

Status: ready-for-human
Blocked by: 07, 08
Requires: none

**需要构建：** 将 `CloseWindow`、`QuitApp`、`Fullscreen`、`Minimize`、`Toggle`（启用/暂停平铺）命令决策与拒绝提示回执迁入核心纯状态机，把平台回退链（如 minimize 属性→按按钮回退、全屏回退）与 Toggle-off 原帧还原收归平台层，删除残留旧命令路由与已废弃端口泄漏字段。

- [x] 核心状态机接管 `CloseWindow`、`QuitApp`（含受保护应用拒绝）、`Fullscreen`（进/出/切换）、`Minimize` 与 `Toggle` 命令，输出对应语义 effect（含拒绝提示所需的 `CommandOutcome` / `Notify`）。
- [x] 平台层承接 `Minimize` / `Fullscreen` 的回退链路编排，以及 `Toggle` 关闭平铺时的全量原帧还原与代理窗解除代理，核心不感知任何回退重试细节。
- [x] 清理已无调用方的旧命令路由与旧端口写入机制/回退泄漏接口（`Reach`、`clamping`、`axes`、`press_minimize_button` 暴露等不再向上穿透到核心；旧 `engine_host/` 宿主路径待票据 10 全量拆轨时统一删除）。
- [x] 新增核心纯函数测试覆盖全部窗口/应用动作、Toggle 往返与拒绝回执；既有 `slat-testkit` 与 `./scripts/test-e2e`（CLI/UDS + App）全绿。
- [ ] 真机回归：关闭窗口、退出应用、全屏切换、最小化回退、Toggle 开关与拒绝 toast 行为无回归（`待人工验收`）。

## ADR-0048 §3 核心行数复核记录

票据 09 完成后，`slat-core` 生产代码共 5,281 行（较票据 08 的 5,062 行净增 219 行，未超过 300 行单次净增复核阈值）。新增代码全部为纯窗口/应用动作与 `ToggleTiling` 状态迁移及 `Notification` 构造，对照 ADR-0048 §6 十项平台泄漏清单逐项核查：零 IO、零时钟、零重试、零 `Reach`、零 `clamping`、零 `WriteAxes`、零 `press_minimize_button` / `press_fullscreen_button` 暴露。回退链编排与 Toggle-off 原帧还原严格留在 `slat-daemon::semantic`。结论：**接受新基线**。
