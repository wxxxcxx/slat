# 04: 删除旧放置状态机，改用 core 达成帧

Status: ready-for-agent
Blocked by: 02 - core 布局状态原语
Requires: none

**需要构建：** 删除 `crates/slat-platform-api/src/legacy/layout/containment.rs` 中的 `WindowTileState`/`evaluate_window_state`/`evaluate_window_state_with_frame` 及其所有引用，统一从 core `PlacementOutcome`/`evaluate_placement`（内部以 `compute_placement` 算达成帧）派生布局效果；API 布局层只保留当前呈现适配（SnapshotProxy/停放细节留给后续呈现迁移），不得再复制钳制/居中数学。把 `LayoutEffect` 作为 API 呈现状态贯穿 settled/interactive/maximize plan/exit placement/dump/probe：原 `WindowTileState::Normal/Centered` 对应真实放置，`SnapshotProxy` 呈现由 API helper 从 core `BelowMinimum` 构造；`MaximizeState`/`MaximizeExit`/`MaximizeExitPlacement`、`planned_window_write`、系统探针与测试适配。不得改变 Normal/Centered/SnapshotProxy/停放的可见行为、数值或诊断语义。旧测试保持测试名并适配新类型/新路径，必要时登记 test-ledger。更新 `scripts/check-workspace`。

- [ ] `rg -n 'pub struct KnownSpaces|pub struct LayoutMemory|pub enum WindowTileState|pub fn evaluate_window_state' crates/slat-platform-api/src/legacy` 无输出（本票负责 WindowTileState/evaluate_window_state 两项；另两项由 02/06 负责）
- [ ] `rg -n 'SnapshotProxy|ParkedRealWindow' crates/slat-core/src` 无输出
- [ ] `cargo test -p slat-core -p slat-platform-api -p slat-system-probe --lib` 全部 `test result: ok`
- [ ] `cargo test --workspace` 退出 0
- [ ] `./scripts/check` 退出 0
- [ ] 旧测试身份已登记 test-ledger；独立提交，提交信息标注 `S3-04`
