# 03: Engine Loop 真机频率与性能契约

Status: claimed

Blocked by: 02 - Engine Loop 运行诊断

Requires: macos-27, accessibility, input-monitoring, performance-tools, screen-recording

Evidence: .scratch/engine-loop/evidence.json

**需要构建：** 在干净 runtime commit 上验证 Engine Loop 的目标频率、实际频率、超时和最长耗时，同时确认空闲成本、拖拽、中文输入和既有交互延迟没有回归。真机结果写入可机器校验的 evidence，不能只用主观“更跟手”作为结论。

- [x] 使用真实 daemon 和 `status` 验证默认目标为 60Hz，实际完成频率、超时次数、最后耗时和最大耗时均可读取。
- [x] 空闲状态下没有 Dirty Mark 时不计入 AX reconcile 工作，同时 Engine Loop 持续运行并记录实际频率。
- [ ] 连续拖动和中文输入期间记录 `actualHz`、`overrunLoops`、`lastFrameMilliseconds`、`maxFrameMilliseconds`，并保留 Spool profile、daemon CPU、WindowServer CPU 与停止 daemon 后的 WindowServer 基线。
- [x] `RM-INPUT-001` 继续验证 Drag to Swap、Drop Zone、内容拖动、Zone 外 reconcile、split handle 和 overlay 不回归。
- [x] `RM-PERF-002` 继续验证连续 split-handle 操作的既有延迟预算。
- [x] 如果现有 case 不能表达 Engine Loop 的目标/实际频率与掉帧语义，新增稳定的 real-machine loop diagnostics case，并同时更新 runner、runbook 与 evidence 契约。
- [x] 文档说明 `loopHz` 是目标 Loop 频率、不是每 Loop 强制执行完整 AX reconcile；被阻塞时实际帧率下降且不补帧。
- [ ] evidence 记录 runtime commit、run ID、环境 profile、命令、结果与关键指标；至少一个超时/掉帧场景与一个正常频率场景有可重复观测。
- [ ] 所有 deterministic、system、core real-machine 与 evidence 门禁按仓库契约通过；缺少所需 profile 时记录 BLOCKED，不写成 PASS。

## Development Evidence

当前 worktree 与 run 均为 dirty development evidence，不是 clean runtime closeout：

- `RM-PERF-003`：run `20261119T174537-48688`，PASS，duration `27.761s`；idle `59.56Hz`、0 次 layout reconcile、daemon CPU `1.47%`、WindowServer CPU `40.71%`；真实拖动 `59.19Hz`、max frame `1550.33ms`（包含启动 reconcile）；IME 形态非标准辅助窗 `59.38Hz`、0 次 layout reconcile；40ms debug-only 注入 `16.04Hz`、连续 `54` 次 overrun、last frame `41.05ms`；停止 daemon 后 WindowServer 基线 `48.72%`。
- `RM-INPUT-001`：run `20261119T173431-43576`，PASS。
- `RM-PERF-002`：run `20261119T173505-43763`，PASS。
- `./scripts/test-system`：PASS。
- core suite：run `20261119T173709-44167`，15 PASS，3 BLOCKED；`RM-FOCUS-002`、`RM-DISPLAY-001`、`RM-DISPLAY-003` 因当前只有单显示器而 BLOCKED。
- `./scripts/cleanup-system-probes --check`：PASS。

仍待 clean runtime commit 完成：machine-readable evidence 的 `runtime_commit`、干净 manifest、真实第三方中文输入法候选窗人工 observation，以及 core suite 的 dual-display BLOCKED cases。
