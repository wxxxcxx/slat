Status: ready-for-agent
Blocked by: none
Requires: standin-capture-and-recovery-polish
Evidence: .scratch/standin-capture-and-recovery-polish/evidence-01.json

# 01 - Keep Last Snapshot on Capture Failure & Guard Silent Stand-In Retire

## 目标

按 `.scratch/standin-capture-and-recovery-polish/spec.md` 修复切 Space 时截图失败把替身清空成 `Blank`、静默 `retire`/`dismiss` 缺少诊断或误撤非当前 Space 常驻替身的问题，跑通全量 7 条确定性门禁。

## 范围

1. `crates/spool-daemon/src/standin_host/engine.rs`：`capture_failed` 保留已呈现替身的上一次有效截图（不传 `Blank` 清空），并给 `retain_presented` 等静默 `retire` 路径补齐有界 `Notice` 诊断。
2. `crates/spool-daemon/src/engine_host/standins/floating.rs`（`retain_managed_standins`、`forget_windows_from_other_spaces_and_dismiss`）及 `space_recover.rs`：核查并确保切走 Space 时绝不误撤其他 Known Space 的常驻替身；切回可见 Space 首次 `SpaceChanged` reconcile 即刻恢复缺失替身。
3. 新增确定性回归测试、双向登记 `RM-STANDIN-REAPPEAR-001`（`待人工验收`）、落盘 `evidence-01.json`，跑通全量 7 条确定性门禁。

## 验收标准

- [ ] 截图流失败时已呈现的替身保留上一张截图，不再清空为 `Blank`。
- [ ] 切走 Space 不误撤其他 Known Space 的常驻替身；所有 `retire`/`dismiss` 路径有诊断可追踪。
- [ ] 全量 7 条确定性门禁全绿，`RM-STANDIN-REAPPEAR-001` 双向登记完成。
