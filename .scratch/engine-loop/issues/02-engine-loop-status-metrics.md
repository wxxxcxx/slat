# 02: Engine Loop 运行诊断

Status: ready-for-agent

Blocked by: 01 - Engine Loop 单周期调度与 loopHz

Requires: none

**需要构建：** daemon 在内存中记录 Engine Loop 的运行指标，并通过 `status` 暴露；CLI `status` 展示实际频率、超时次数和最大 Loop 耗时。观测保持轻量，不每 Loop 写日志，也不改变 Loop 调度行为。

- [ ] `status` 返回 `engineLoop` 对象，至少包含 `targetHz`、`actualHz`、`completedLoops`、`overrunLoops`、`lastFrameMilliseconds`、`maxFrameMilliseconds`。
- [ ] `targetHz` 来自当前生效的 `loopHz`；`actualHz` 根据实际完成的 Engine Loop 与观测时长计算。
- [ ] Loop 耗时只在完整周期结束后记入 `lastFrameMilliseconds` 和最大值；超过目标间隔的 Loop 增加 `overrunLoops`。
- [ ] CLI `spool status` 展示 Engine Loop 目标/实际 Hz、超时数和最大耗时。
- [ ] 指标通过 `status` 查询时可读取，但指标更新本身不得每 Loop 写日志或触发额外 AX 工作。
- [ ] 缺少 `engineLoop` 字段的旧 daemon payload 仍可由 CLI 安全显示，不影响已有 status 字段。
- [ ] 测试覆盖指标计算、Loop 超时统计、RPC payload 和 CLI 渲染。

