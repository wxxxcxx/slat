# 05: restore 纯几何/类型/分组迁入 core

Status: ready-for-agent
Blocked by: 01 - 配置与键位值类型/解析迁入 core
Requires: none

**需要构建：** 把 `legacy/restore` 中的纯几何（`centered`、`is_offscreen`、`frame_is_visible`、`reanchored_park_frame`）、常量与结果/分组类型（`RESCUE_SIZE`、`RESTORE_*`、`RescueOutcome`、`RescueSummary`、`RestoreGroup`、`group_windows_by_pid`）迁入 `slat-core` 的 restore 纯模块；依赖诊断/窗口读写端口与线程等待的 `RestoreService`/`ParallelRestoreService`/`restore/core` IO 编排留在 API（零 IO 约束，不在 S3 迁 core），改为引用 core 纯类型。删除 `legacy/mod.rs` 中已迁出项的导出，更新 daemon、CLI、system-probe、测试与 `scripts/check-workspace`；旧测试随迁入 core，路径变化登记 test-ledger。保持救援/恢复几何与结果计数语义不变。

- [ ] `rg -n 'pub fn centered|pub fn is_offscreen|pub fn frame_is_visible|pub fn reanchored_park_frame|pub struct RescueOutcome|pub fn group_windows_by_pid' crates/slat-platform-api/src/legacy` 无输出
- [ ] `rg -n 'pub fn reanchored_park_frame|pub struct RescueOutcome' crates/slat-core/src` 命中
- [ ] `cargo test -p slat-core -p slat-platform-api -p slat-cli --lib` 全部 `test result: ok`
- [ ] `cargo test --workspace` 退出 0
- [ ] `./scripts/check` 退出 0
- [ ] 旧测试身份已登记 test-ledger；独立提交，提交信息标注 `S3-05`
