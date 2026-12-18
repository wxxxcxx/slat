Status: ready-for-agent
Blocked by: none
Requires: space-switch-standin-recovery
Evidence: .scratch/space-switch-standin-recovery/evidence-01.json

# 01 - Fix Interrupted Resident Stand-In Dismissal & Visible-Space Recovery

## 目标

按 `.scratch/space-switch-standin-recovery/spec.md` 修复系统快捷键切换 Space 再切回后常驻替身窗口缺失的 bug（保持单 Space 可见方案），补齐确定性回归测试与真机项登记，跑通全量 7 条确定性门禁。

## 范围

1. `crates/spool-daemon/src/engine_host/transition/host.rs`：`finalize_interrupted_transition` 的 `landing: None` 分支改为停止在途动画并将常驻替身贴齐最终目标槽位（保持 `Resident`、不 `dismiss`、不 `unregister_snapshot`）。
2. `crates/spool-daemon/src/engine_host/standins/space.rs`：补齐不变量——当前可见 Space 中 `LayoutMemory` 为 `SnapshotProxy` 但不在 `presented_standins()` 的窗口自动补呈现在当前 Space。
3. `crates/spool-daemon/src/standin_host/engine.rs`：修正 `capture_failed` 状态一致性。
4. `crates/spool-daemon/src/engine_host/dump/window.rs`：让 dump 真实反映代理窗口的呈现状态。
5. 新增确定性回归测试、双向登记真机验收项 `RM-STANDIN-SPACE-RECOVERY-001`（`待人工验收`）、落盘 `evidence-01.json`，跑通全量 7 条确定性门禁命令。

## 验收标准

- [ ] `landing: None` 中断不再 `dismiss`/`unregister_snapshot` 常驻替身；切回原 Space 时替身保持单 Space 可见且正常显示。
- [ ] 可见 Space 中 `SnapshotProxy` 缺失代理时 reconcile 自动补拉起；`capture_failed` 状态一致；dump 真实反映代理呈现状态。
- [ ] 全量 7 条确定性验证命令全绿：`cargo test --workspace`、`swift test --package-path .`、`./scripts/check`、`./scripts/test-fast`、`./scripts/test-contract`、`./scripts/test-e2e`、`./scripts/build`。
- [ ] 真机验收项（待人工验收）：系统快捷键反复切换 Space 后 Space 1 常驻替身始终正常显示。
