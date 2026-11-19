# 02: Engine Loop 运行诊断

Status: resolved

Blocked by: 01 - Engine Loop 单周期调度与 loopHz

Requires: none

Evidence: .scratch/engine-loop/evidence-runtime.json

**需要构建：** daemon 在内存中记录 Engine Loop 的运行指标，并通过 `status` 暴露；CLI `status` 展示实际频率、超时次数和最大 Loop 耗时。观测保持轻量，不每 Loop 写日志，也不改变 Loop 调度行为。

- [x] `status` 返回 `engineLoop` 对象，至少包含 `targetHz`、`actualHz`、`completedLoops`、`overrunLoops`、`lastFrameMilliseconds`、`maxFrameMilliseconds`，并补充 `maxFrameMillisecondsScope`、`completedReconciles` 与 `dirtyReasonCounts`。
- [x] `targetHz` 来自当前生效的 `loopHz`；`actualHz` 根据实际完成的 Engine Loop 与观测时长计算。
- [x] Loop 耗时只在完整周期结束后记入 `lastFrameMilliseconds` 和最大值；超过目标间隔的 Loop 增加 `overrunLoops`。
- [x] CLI `spool status` 展示 Engine Loop 目标/实际 Hz、超时数和最大耗时。
- [x] 指标通过 `status` 查询时可读取，但指标更新本身不得每 Loop 写日志或触发额外 AX 工作。
- [x] 缺少 `engineLoop` 字段的旧 daemon payload 仍可由 CLI 安全显示，不影响已有 status 字段。
- [x] 测试覆盖指标计算、Loop 超时统计、RPC payload 和 CLI 渲染。

## Answer

`status.engineLoop` 现在由同一份稳定 wire DTO 承载 Engine Loop 与结构化活动诊断：六个基础字段之外，增加恒为 `daemonLifetime` 的 `maxFrameMillisecondsScope`、生命周期累计 `completedReconciles`，以及按稳定 camelCase DirtyReason 键累计的 `dirtyReasonCounts`。旧 payload 缺少新增字段时由 serde default 兼容。

验证：`cargo test -p spool-domain reconcile::tests`、`cargo test -p spool-daemon engine_loop::tests`、`cargo test -p spool-daemon engine_loop_status_includes_dirty_reason_counts_and_completed_reconciles`、`cargo test -p spool-daemon status_payload_exposes_engine_loop_metrics`、`cargo test -p spool-cli status::tests`。Ticket 保持 claimed，等待 ticket 03 的 clean runtime evidence。
