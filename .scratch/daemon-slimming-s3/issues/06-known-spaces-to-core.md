# 06: KnownSpaces 状态机迁入 core

Status: resolved
Blocked by: 02 - core 布局状态原语, 04 - 删除旧放置状态机
Requires: none

**需要构建：** 把 `legacy/known_spaces` 的 `KnownSpaces`、`KnownSpaceState`、`KnownSpaceView`、Maximize 状态/结果、查询/迁移/比例/顺序/焦点命令/monocle 决策与 live-window reconcile 纯状态机迁入 `slat-core`，使用 core 的 `ContainerTree`、`FloatingClassificationCache`、`LayoutConfig` 与泛型 `LayoutMemory<E: LayoutRecord, F>`；core 不出现 park/proxy/standin/SnapshotProxy/ParkedRealWindow 等呈现词汇，Maximize 状态不保存 `target_was_parked`/`target_was_proxy` 呈现标记（API 从泛型记录解释）。`LiveWindow` 通过 core 纯事实 trait 实现接入（API 为 `LiveWindow` 实现）；依赖 `DiagnosticsReporting`/`StandInPresenter`/`WindowReading`/`WindowWriting` 的布局桥接方法放 API 扩展 trait；API/daemon/probe 用本地类型别名固定 `LayoutEffect`/`WindowLimits`。删除 `legacy/mod.rs` 中 KnownSpaces 相关导出，更新所有消费者与 `scripts/check-workspace`。旧测试随迁入 core（保持测试名；路径变化登记 test-ledger），补齐 core 纯状态测试。保持所有链/比例/浮动/Maximize/规则覆盖/焦点/迁移行为不变。

- [x] `rg -n 'pub struct KnownSpaces|pub struct LayoutMemory|pub enum WindowTileState|pub fn evaluate_window_state' crates/slat-platform-api/src/legacy` 无输出
- [x] `rg -n 'pub struct KnownSpaces' crates/slat-core/src` 命中
- [x] `rg -n 'SnapshotProxy|ParkedRealWindow' crates/slat-core/src` 无输出
- [x] `rg -ni 'park|proxy|standin' crates/slat-core/src/known_spaces crates/slat-core/src/layout_memory.rs` 无匹配（新迁入 core 代码不携带呈现词汇）
- [x] `cargo test -p slat-core -p slat-engine --lib` 全部 `test result: ok`
- [x] `cargo test --workspace` 退出 0
- [x] `./scripts/check` 退出 0
- [x] 旧测试身份已登记 test-ledger；独立提交，提交信息标注 `S3-06`

## Answer

- 实现 commit：`2619fab2`（S3-06: move KnownSpaces state machine into slat-core）；评审修复 commit：`39bf6958`（清理 `legacy/mod.rs` 残留重导出并更新全部消费者直接引用 core；移除新迁 core 的 park 文档词汇；`check-workspace` 公开面/allowlist 更新；测试身份 `maximize_preserves_durable_layout_truth_and_records_proxy_targets` 改名已登记 test-ledger）。
- `KnownSpaces<E: LayoutRecord, F>`、`KnownSpaceState`/`KnownSpaceView`、Maximize 状态/结果、查询/迁移/比例/顺序/焦点/monocle 与 live-window reconcile 纯状态机迁入 `slat-core` 泛型实现；`LiveWindow` 通过 core 事实 trait 接入；依赖 `DiagnosticsReporting`/`StandInPresenter`/`WindowReading`/`WindowWriting` 的桥接留 API 扩展 trait；API/daemon/probe 以本地类型别名固定 `LayoutEffect`/`WindowLimits`；core 不出现呈现词；旧测试随迁并保留测试名，ledger 已登记。
- 验收输出：
  - `rg -n 'pub struct KnownSpaces|pub struct LayoutMemory|pub enum WindowTileState|pub fn evaluate_window_state' crates/slat-platform-api/src/legacy` → 无输出（rc=1）。
  - `rg -n 'pub struct KnownSpaces' crates/slat-core/src` 命中 `crates/slat-core/src/known_spaces/spaces/lifecycle.rs:12:pub struct KnownSpaces<E: LayoutRecord = Rect, F = ()> {`。
  - `rg -n 'SnapshotProxy|ParkedRealWindow' crates/slat-core/src` → 无输出（rc=1）。
  - `rg -ni 'park|proxy|standin' crates/slat-core/src/known_spaces crates/slat-core/src/layout_memory.rs` → 无输出（rc=1）。
  - `cargo test -p slat-core -p slat-engine --lib`：230 passed、57 passed，全部 `test result: ok`；`cargo test --workspace` 退出 0；`./scripts/check` 退出 0。

### 最终验收（runtime commit `39bf6958`，worktree clean）

- `cargo test -p slat-core -p slat-engine --lib`：`test result: ok. 230 passed; 0 failed`（slat-core），`test result: ok. 57 passed; 0 failed`（slat-engine）。
- `cargo test --workspace`：退出 0；所有 `test result: ok`，0 failed（slat-core 230、slat-platform-api 313、slat-daemon 936、slat-engine 57、slat-config 99、slat-platform-macos 487、slat-system-probe 96 等）。
- `./scripts/check`：退出 0（`workspace checks passed`、`document contracts passed`、`14 hook test(s) passed.`）。
- 真机 `./scripts/real-machine-regression run --suite core --json`：run `20270101T142007-27787`，commit `39bf69582ff5a839eca78c6014dc15e483e279bc`，`dirty: false`，`18 PASS / 0 FAIL / 9 BLOCKED`（suite 状态 `BLOCKED`、退出码 3，与 `2bad9479` 基线 `20270101T025248-72443` 的 18 PASS / 0 FAIL / 9 BLOCKED 一致）。9 个 BLOCKED 为单显示器/单 user Space 环境限制（RM-FOCUS-002、RM-SPACE-002、RM-SPACE-003、RM-RULES-001/004/005、RM-DISPLAY-001/003/004），不写成 PASS。
