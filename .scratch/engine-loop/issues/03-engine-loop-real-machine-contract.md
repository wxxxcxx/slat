# 03: Engine Loop 真机频率与性能契约

Status: ready-for-agent

Blocked by: 02 - Engine Loop 运行诊断

Requires: macos-27, accessibility, input-monitoring, performance-tools

Evidence: .scratch/engine-loop/evidence.json

**需要构建：** 在干净 runtime commit 上验证 Engine Loop 的目标频率、实际频率、超时和最长耗时，同时确认空闲成本、拖拽、中文输入和既有交互延迟没有回归。真机结果写入可机器校验的 evidence，不能只用主观“更跟手”作为结论。

- [ ] 使用真实 daemon 和 `status` 验证默认目标为 60Hz，实际完成频率、超时次数、最后耗时和最大耗时均可读取。
- [ ] 空闲状态下没有 Dirty Mark 时不计入 AX reconcile 工作，同时 Engine Loop 持续运行并记录实际频率。
- [ ] 连续拖动和中文输入期间记录 `actualHz`、`overrunLoops`、`lastFrameMilliseconds`、`maxFrameMilliseconds`，并保留 Spool profile、daemon CPU、WindowServer CPU 与停止 daemon 后的 WindowServer 基线。
- [ ] `RM-INPUT-001` 继续验证 Drag to Swap、Drop Zone、内容拖动、Zone 外 reconcile、split handle 和 overlay 不回归。
- [ ] `RM-PERF-002` 继续验证连续 split-handle 操作的既有延迟预算。
- [ ] 如果现有 case 不能表达 Engine Loop 的目标/实际频率与掉帧语义，新增稳定的 real-machine loop diagnostics case，并同时更新 runner、runbook 与 evidence 契约。
- [ ] 文档说明 `loopHz` 是目标 Loop 频率、不是每 Loop 强制执行完整 AX reconcile；被阻塞时实际帧率下降且不补帧。
- [ ] evidence 记录 runtime commit、run ID、环境 profile、命令、结果与关键指标；至少一个超时/掉帧场景与一个正常频率场景有可重复观测。
- [ ] 所有 deterministic、system、core real-machine 与 evidence 门禁按仓库契约通过；缺少所需 profile 时记录 BLOCKED，不写成 PASS。
