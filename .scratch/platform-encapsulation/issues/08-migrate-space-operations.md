# 08: 绞杀迁移——Space 切换、跨 Space 移动与 Space 生命周期

Status: ready-for-agent
Blocked by: 05, 06
Requires: none

**需要构建：** 将 Space 切换意图、携窗跨 Space 移动与 Space 增删移决策迁入核心纯状态机；平台层彻底吸收在途 Space 切换的步进累加与基准计算（ADR-0039）、跨 Space 移动不确定性与成员回读，对外只产出收敛后的拓扑与成员 `CoreEvent`，删除旧 Space 决策与 `origin` / `Indeterminate` 泄漏路径。

- [ ] 核心状态机处理 Space 切换目标解析、携窗跨 Space 移动（含 `follow`）与 Space 增删移决策，输出 `SwitchSpace`、`MoveToSpace`、`CreateSpace`、`DestroySpace`、`MoveSpace` 语义 effect 与同步 `CommandOutcome`。
- [ ] 平台层内部维护在途 Space 切换步进累加与基准（ADR-0039），以及跨 Space 移动的成员回读确认；过渡期不向核心发送抖动中间事件，仅在事实收敛后发送最终一致的拓扑/成员 `CoreEvent`。
- [ ] 后台 Space 预排版继续走同一核心布局计算，平台层按可见性跳过后台 AppKit 动画、直接落盘终态。
- [ ] 删除核心与旧端口中的 `origin`、`Indeterminate` 等时序/不确定性泄漏及旧 Space 决策路径。
- [ ] 新增核心纯函数测试与平台层「时序收敛 / 最终一致不回退」集成测试，既有 `slat-testkit` Space 集成测试全绿。
- [ ] 真机回归：连续切 Space、携窗跨 Space（含 follow 与源 Space 预排版）及 Space 增删移无回归（`待人工验收`）。
