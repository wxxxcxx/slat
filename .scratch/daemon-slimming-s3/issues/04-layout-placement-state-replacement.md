# 04: 删除旧放置状态机，改用 core 达成帧

Status: resolved
Blocked by: 02 - core 布局状态原语
Requires: none

**需要构建：** 删除 `crates/slat-platform-api/src/legacy/layout/containment.rs` 中的 `WindowTileState`/`evaluate_window_state`/`evaluate_window_state_with_frame` 及其所有引用，统一从 core `PlacementOutcome`/`evaluate_placement`（内部以 `compute_placement` 算达成帧）派生布局效果；API 布局层只保留当前呈现适配（SnapshotProxy/停放细节留给后续呈现迁移），不得再复制钳制/居中数学。把 `LayoutEffect` 作为 API 呈现状态贯穿 settled/interactive/maximize plan/exit placement/dump/probe：原 `WindowTileState::Normal/Centered` 对应真实放置，`SnapshotProxy` 呈现由 API helper 从 core `BelowMinimum` 构造；`MaximizeState`/`MaximizeExit`/`MaximizeExitPlacement`、`planned_window_write`、系统探针与测试适配。不得改变 Normal/Centered/SnapshotProxy/停放的可见行为、数值或诊断语义。旧测试保持测试名并适配新类型/新路径，必要时登记 test-ledger。更新 `scripts/check-workspace`。

- [x] `rg -n 'pub struct KnownSpaces|pub struct LayoutMemory|pub enum WindowTileState|pub fn evaluate_window_state' crates/slat-platform-api/src/legacy` 无输出（本票负责 WindowTileState/evaluate_window_state 两项；另两项由 02/06 负责）
- [x] `rg -n 'SnapshotProxy|ParkedRealWindow' crates/slat-core/src` 无输出
- [x] `cargo test -p slat-core -p slat-platform-api -p slat-system-probe --lib` 全部 `test result: ok`
- [x] `cargo test --workspace` 退出 0
- [x] `./scripts/check` 退出 0
- [x] 旧测试身份已登记 test-ledger；独立提交，提交信息标注 `S3-04`

## Answer

- 实现 commits：`3a8f6e2a`（S3-04: replace WindowTileState with core placement outcomes and LayoutEffect）+ `1405755f`（S3-04: integrate layout placement replacement，合入 S3-02 冲突解决）；评审修复 commit：`39bf6958`（`MaximizeWindowDisposition::Park` 中性化为 `Offscreen`，清理 legacy 残留重导出）。
- 删除 `WindowTileState`/`evaluate_window_state*` 及其引用；放置达成帧统一由 core `PlacementOutcome`/`evaluate_placement`/`compute_placement` 计算，API 布局层保留 `LayoutEffect` 呈现适配（SnapshotProxy/off-screen 细节不变）并由 core 结果派生；Maximize plan/exit、dump、probe 与测试同步适配。测试名与路径未变，无新增 ledger 行，`check-ledger` 通过。
- 验收输出：
  - `rg -n 'pub struct KnownSpaces|pub struct LayoutMemory|pub enum WindowTileState|pub fn evaluate_window_state' crates/slat-platform-api/src/legacy` → 无输出（rc=1）。
  - `rg -n 'SnapshotProxy|ParkedRealWindow' crates/slat-core/src` → 无输出（rc=1）。
  - `cargo test -p slat-core -p slat-platform-api -p slat-system-probe --lib` 在最终 workspace run 中通过（230 / 313 / 96，0 failed）；`cargo test --workspace` 退出 0；`./scripts/check` 退出 0。

### 最终验收（runtime commit `39bf6958`，worktree clean）

- `cargo test -p slat-core -p slat-engine --lib`：`test result: ok. 230 passed; 0 failed`（slat-core），`test result: ok. 57 passed; 0 failed`（slat-engine）。
- `cargo test --workspace`：退出 0；所有 `test result: ok`，0 failed（slat-core 230、slat-platform-api 313、slat-daemon 936、slat-engine 57、slat-config 99、slat-platform-macos 487、slat-system-probe 96 等）。
- `./scripts/check`：退出 0（`workspace checks passed`、`document contracts passed`、`14 hook test(s) passed.`）。
- 真机 `./scripts/real-machine-regression run --suite core --json`：run `20270101T142007-27787`，commit `39bf69582ff5a839eca78c6014dc15e483e279bc`，`dirty: false`，`18 PASS / 0 FAIL / 9 BLOCKED`（suite 状态 `BLOCKED`、退出码 3，与 `2bad9479` 基线 `20270101T025248-72443` 的 18 PASS / 0 FAIL / 9 BLOCKED 一致）。9 个 BLOCKED 为单显示器/单 user Space 环境限制（RM-FOCUS-002、RM-SPACE-002、RM-SPACE-003、RM-RULES-001/004/005、RM-DISPLAY-001/003/004），不写成 PASS。
