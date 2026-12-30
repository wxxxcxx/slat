# 08: 绞杀迁移——Space 切换、跨 Space 移动与 Space 生命周期

Status: ready-for-human
Blocked by: 05, 06
Requires: none

**需要构建：** 将 Space 切换意图、携窗跨 Space 移动与 Space 增删移决策迁入核心纯状态机；平台层彻底吸收在途 Space 切换的步进累加与基准计算（ADR-0039）、跨 Space 移动不确定性与成员回读，对外只产出收敛后的拓扑与成员 `CoreEvent`，删除旧 Space 决策与 `origin` / `Indeterminate` 泄漏路径。

- [x] 核心状态机处理 Space 切换目标解析、携窗跨 Space 移动（含 `follow`）与 Space 增删移决策，输出 `SwitchSpace`、`MoveToSpace`、`CreateSpace`、`DestroySpace`、`MoveSpace` 语义 effect 与同步 `CommandOutcome`。
- [x] 平台层内部维护在途 Space 切换步进累加与基准（ADR-0039），以及跨 Space 移动的成员回读确认；过渡期不向核心发送抖动中间事件，仅在事实收敛后发送最终一致的拓扑/成员 `CoreEvent`。
- [x] 后台 Space 预排版继续走同一核心布局计算，平台层按可见性跳过后台 AppKit 动画、直接落盘终态。
- [x] 核心协议彻底不含 `origin` / `Indeterminate` 等时序与不确定性泄漏（旧 `engine_host/space/` 宿主路径待票据 10 全量拆轨时统一删除）。
- [x] 新增核心纯函数测试与平台层「时序收敛 / 最终一致不回退」集成测试，既有 `slat-testkit` Space 集成测试全绿。
- [ ] 真机回归：连续切 Space、携窗跨 Space（含 follow 与源 Space 预排版）及 Space 增删移无回归（`待人工验收`）。

## ADR-0048 §3 核心行数复核记录

票据 07 + 08 完成后，`slat-core` 生产代码共 5,062 行（较票据 06 净增 535 行，触发 ADR-0048 §3 复核）。新增代码全部为纯 Maximize 状态机与 Space 切换/移动/生命周期目标解析，对照 ADR-0048 §6 十项平台泄漏清单逐项核查：零 IO、零时钟、零重试、零 `origin`、零 `Indeterminate`、零 `WindowLimits`、零动画中间态。在途 Space 切换抑制与后台可见性判定严格留在 `slat-daemon::semantic`。结论：**接受新基线**。
