# 05: restore 纯几何/类型/分组迁入 core

Status: resolved
Blocked by: 01 - 配置与键位值类型/解析迁入 core
Requires: none

**需要构建：** 把 `legacy/restore` 中的纯几何（`centered`、`is_offscreen`、`frame_is_visible`、`reanchored_park_frame`）、常量与结果/分组类型（`RESCUE_SIZE`、`RESTORE_*`、`RescueOutcome`、`RescueSummary`、`RestoreGroup`、`group_windows_by_pid`）迁入 `slat-core` 的 restore 纯模块；依赖诊断/窗口读写端口与线程等待的 `RestoreService`/`ParallelRestoreService`/`restore/core` IO 编排留在 API（零 IO 约束，不在 S3 迁 core），改为引用 core 纯类型。删除 `legacy/mod.rs` 中已迁出项的导出，更新 daemon、CLI、system-probe、测试与 `scripts/check-workspace`；旧测试随迁入 core，路径变化登记 test-ledger。保持救援/恢复几何与结果计数语义不变。

- [x] `rg -n 'pub fn centered|pub fn is_offscreen|pub fn frame_is_visible|pub fn reanchored_park_frame|pub struct RescueOutcome|pub fn group_windows_by_pid' crates/slat-platform-api/src/legacy` 无输出
- [x] `rg -n 'pub fn reanchored_park_frame|pub struct RescueOutcome' crates/slat-core/src` 命中
- [x] `cargo test -p slat-core -p slat-platform-api -p slat-cli --lib` 全部 `test result: ok`
- [x] `cargo test --workspace` 退出 0
- [x] `./scripts/check` 退出 0
- [x] 旧测试身份已登记 test-ledger；独立提交，提交信息标注 `S3-05`

## Answer

- 实现 commit：`cf32943c`（S3-05: move pure restore geometry, constants, and grouping to slat-core）；评审修复 commit：`39bf6958`（为 restore 范围补 `.scratch/daemon-slimming-s3/README.md` 说明，清理 legacy 重导出）。
- 迁入 `slat-core::restore`：`centered`、`is_offscreen`、`frame_is_visible`、`reanchored_park_frame`、`RESCUE_SIZE`/`RESTORE_*`、`RescueOutcome`/`RescueSummary`、`RestoreGroup`/`group_windows_by_pid`。依赖端口/线程/IO 的 `RestoreService`、`ParallelRestoreService` 与 `restore/core` 编排留在 API（零 IO 约束，README 明示属于 S3 范围决定）；旧测试身份迁移已登记 test-ledger。
- 验收输出：
  - `rg -n 'pub fn centered|pub fn is_offscreen|pub fn frame_is_visible|pub fn reanchored_park_frame|pub struct RescueOutcome|pub fn group_windows_by_pid' crates/slat-platform-api/src/legacy` → 无输出（rc=1）。
  - `rg -n 'pub fn reanchored_park_frame|pub struct RescueOutcome' crates/slat-core/src` 命中：
    - `crates/slat-core/src/restore/geometry.rs:47:pub fn reanchored_park_frame(`
    - `crates/slat-core/src/restore/types.rs:22:pub struct RescueOutcome {`
  - `cargo test -p slat-core -p slat-platform-api -p slat-cli --lib` 在最终 workspace run 中通过（slat-core 230、api 313、cli 3，0 failed）；`cargo test --workspace` 退出 0；`./scripts/check` 退出 0。

### 最终验收（runtime commit `39bf6958`，worktree clean）

- `cargo test -p slat-core -p slat-engine --lib`：`test result: ok. 230 passed; 0 failed`（slat-core），`test result: ok. 57 passed; 0 failed`（slat-engine）。
- `cargo test --workspace`：退出 0；所有 `test result: ok`，0 failed（slat-core 230、slat-platform-api 313、slat-daemon 936、slat-engine 57、slat-config 99、slat-platform-macos 487、slat-system-probe 96 等）。
- `./scripts/check`：退出 0（`workspace checks passed`、`document contracts passed`、`14 hook test(s) passed.`）。
- 真机 `./scripts/real-machine-regression run --suite core --json`：run `20270101T142007-27787`，commit `39bf69582ff5a839eca78c6014dc15e483e279bc`，`dirty: false`，`18 PASS / 0 FAIL / 9 BLOCKED`（suite 状态 `BLOCKED`、退出码 3，与 `2bad9479` 基线 `20270101T025248-72443` 的 18 PASS / 0 FAIL / 9 BLOCKED 一致）。9 个 BLOCKED 为单显示器/单 user Space 环境限制（RM-FOCUS-002、RM-SPACE-002、RM-SPACE-003、RM-RULES-001/004/005、RM-DISPLAY-001/003/004），不写成 PASS。
