Status: ready-for-agent
Blocked by: none
Requires: clamped-standin-retention
Evidence: .scratch/clamped-standin-retention/evidence-01.json

# 01 - Retain Resident Stand-In When Real Window Is Application-Clamped

## 目标

按 `.scratch/clamped-standin-retention/spec.md` 修复应用 clamp 拒落目标槽位时 `finish_effect` 误触发 `dismiss_with_fade` 撤掉常驻替身的根因（详见 `/tmp/facts-standin-pop-in.md`），补齐确定性回归测试、诊断日志与真机登记，跑通全量 7 条确定性门禁。

## 范围

1. `crates/spool-domain/src/layout/effect.rs` 及调用点：仅在真实窗口真正落位且 `last_applied` 转为非 `SnapshotProxy` 时调用 `dismiss_with_fade`；若真实窗口被应用 clamp / 仍保持 `SnapshotProxy`，保留常驻替身不撤掉。
2. 补齐 `last_applied` 维持/翻回 `SnapshotProxy` 时的有界 `Notice` 诊断。
3. 新增确定性回归测试（clamped 保留替身、正常落位仍淡出替身），双向登记 `RM-STANDIN-CLAMP-RETAIN-001`（`待人工验收`），落盘 `evidence-01.json`，跑通全量 7 条确定性门禁。

## 验收标准

- [ ] 应用 clamp 拒落时常驻替身不被 `dismiss_with_fade`，切回 Space 1 直接原生显示不再先空后弹。
- [ ] 正常落位窗口仍走平滑淡出还原流程。
- [ ] 全量 7 条确定性门禁全绿，`RM-STANDIN-CLAMP-RETAIN-001` 双向登记完成。
