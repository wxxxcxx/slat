# 03: Engine Loop 真机频率与性能契约

Status: resolved

Blocked by: 02 - Engine Loop 运行诊断

Requires: macos-27, accessibility, input-monitoring, performance-tools, screen-recording

Evidence: .scratch/engine-loop/evidence.json

**需要构建：** 在干净 runtime commit 上验证 Engine Loop 的目标频率、实际频率、超时和最长耗时，同时确认空闲成本、拖拽、中文输入和既有交互延迟没有回归。真机结果写入可机器校验的 evidence，不能只用主观“更跟手”作为结论。

- [x] 使用真实 daemon 和 `status` 验证默认目标为 60Hz，实际完成频率、超时次数、最后耗时和最大耗时均可读取。
- [x] 空闲状态下没有 Dirty Mark 时不计入 AX reconcile 工作，同时 Engine Loop 持续运行并记录实际频率。
- [x] 连续拖动和中文输入期间记录 `actualHz`、`overrunLoops`、`lastFrameMilliseconds`、`maxFrameMilliseconds`，并保留 Spool profile、daemon CPU、WindowServer CPU 与停止 daemon 后的 WindowServer 基线。
- [x] `RM-INPUT-001` 继续验证 Drag to Swap、Drop Zone、内容拖动、Zone 外 reconcile、split handle 和 overlay 不回归。
- [x] `RM-PERF-002` 继续验证连续 split-handle 操作的既有延迟预算。
- [x] 如果现有 case 不能表达 Engine Loop 的目标/实际频率与掉帧语义，新增稳定的 real-machine loop diagnostics case，并同时更新 runner、runbook 与 evidence 契约。
- [x] 文档说明 `loopHz` 是目标 Loop 频率、不是每 Loop 强制执行完整 AX reconcile；被阻塞时实际帧率下降且不补帧。
- [x] evidence 记录 runtime commit、run ID、环境 profile、命令、结果与关键指标；至少一个超时/掉帧场景与一个正常频率场景有可重复观测。
- [x] 所有 deterministic、system、core real-machine 与 evidence 门禁按仓库契约通过；缺少所需 profile 时记录 BLOCKED，不写成 PASS。

## Runtime Evidence

Clean runtime code commit：`4648614fc5fbf1303f8b43b3f443e508e7744ac0`，worktree clean。

- `RM-PERF-003`：run `20261119T184708-72728`，PASS，duration `28.34s`。正常 fixture 只写 `keys = {}` 并省略 `loopHz`，status 仍报告 `targetHz=60`。idle `59.04Hz`、`completedReconciles +0`、DirtyReason delta 为空；真实拖动 `52.57Hz`、2 次 completed reconcile；IME 形态辅助窗 `59.37Hz`、`completedReconciles +0`；40ms debug-only 注入 `5.30Hz`、18/18 overrun、last frame `41.04ms`。所有正常阶段 `windowAppeared/windowVanished` delta 均为 0。
- `RM-INPUT-001`：run `20261119T184745-72947`，PASS。
- `RM-PERF-002`：run `20261119T184818-73087`，PASS。
- Full core：run `20261119T184842-73180`，15 PASS / 3 BLOCKED / 0 FAIL；`RM-FOCUS-002`、`RM-DISPLAY-001`、`RM-DISPLAY-003` 因单显示器 BLOCKED。
- `./scripts/test-system`：PASS；cleanup 无残留。
- `release_build_stall_injection`：`NOT OBSERVED`，未伪装为 PASS。
- `maxFrameMilliseconds` 明确为 daemon 生命周期累计值；stall 场景同时记录 last-frame 与 overrun delta，startup high-watermark 遮蔽时不以 lifetime max 冒充场景最大值。
- 真实第三方中文输入法候选窗仍需人工 observation；自动 case 只验证 synthetic nonstandard auxiliary-window 边界。

本票保持 `claimed`，因为当前主机缺少双屏 profile，且真实中文输入法候选窗尚需人工证据。`Current HEAD Evidence` 保持 PENDING，不伪造最终 PASS。


## Answer

Clean runtime code commit：`2180695caa41b4f1454b1a8490d9e9a3d85a6fe9`，worktree clean。

- `RM-PERF-003`：core run `20261119T212018-3473`，PASS；默认 targetHz 60，idle 59.01Hz，真实拖动 48.20Hz，IME 形态辅助窗 59.32Hz，40ms 注入 15.21Hz 且 53/53 Loop overrun。
- `RM-INPUT-001`：core PASS，duration `28.731s`。
- `RM-PERF-002`：core PASS，duration `15.427s`。
- Full core：run `20261119T212018-3473`，18 PASS / 0 BLOCKED / 0 FAIL；双屏 `RM-FOCUS-002`、`RM-DISPLAY-001`、`RM-DISPLAY-003` 均 PASS。
- 真实第三方中文输入法候选窗人工采样 PASS：61 秒内约 `59.52Hz`，仅 1 次普通 `applicationActivated` reconcile，`windowAppeared` 与 `windowVanished` delta 均为 0。原始 before/samples/summary 在 `.build/real-machine-regression/20261119T214701-manual-ime/evidence/`。
- 双屏期间发现并修复 floating display round-trip clamp 后位置不可逆的问题；`RM-DISPLAY-003` 独立 run `20261119T212522-4926` 与 core run 均 PASS。
- `release_build_stall_injection`：`NOT OBSERVED`，未伪装为 PASS。
