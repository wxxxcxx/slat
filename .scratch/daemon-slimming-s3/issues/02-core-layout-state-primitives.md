# 02: core 布局状态原语（tree/spine/floating/floating_geometry/LayoutMemory/placement）

Status: resolved
Blocked by: 01 - 配置与键位值类型/解析迁入 core
Requires: none

**需要构建：** 把 `legacy/tree` 与 `legacy/chain/spine`、`legacy/floating` 的纯分类器/分类缓存、`legacy/floating_geometry.rs` 全部迁入 `slat-core`；在 core 新增零呈现的泛型 `LayoutMemory<E: LayoutRecord, F>`（保存泛型布局记录/事实负载、window facts、失配重试、compositor 确认、pending landing 等纯状态机；`LayoutRecord` 只暴露 `frame`/`visible_rect`/`hides_real_window`/`reanchor_offscreen` 几何语义，core 不出现 SnapshotProxy/ParkedRealWindow/proxied/accommodated/standin/park 词汇）；把容差常量、`rectangles_within_tolerance`、`calculate_offscreen_rect` 与纯 `PlacementOutcome`/`evaluate_placement`（以 `compute_placement` 为准，返回 Normal/Centered/BelowMinimum 纯几何）放入 core。API 为 `LayoutEffect` 实现 `LayoutRecord`，用 API 扩展 trait 保留 `has_standin_proxy`/`projected_snapshot_target`/`record_resident_proxy` 等呈现专属投影，并把布局 pass、known_spaces、daemon 的 memory 访问改为 core 泛型类型+扩展方法（API 内可用本地类型别名，不把 `LayoutMemory` 结构体留在 legacy）。`LiveWindow` 依赖的分类/最大化适配保留在 API（作为 core 纯分类的适配器）。旧测试随迁入 core 或保留在 API 覆盖适配器，路径变化登记 test-ledger；更新 `scripts/check-workspace`。保持所有既有行为/数值不变。

- [x] `rg -n 'pub struct LayoutMemory|pub struct ContainerTree|pub struct FloatingClassificationCache|pub struct FloatingGeometry' crates/slat-platform-api/src/legacy` 无输出
- [x] `rg -n 'SnapshotProxy|ParkedRealWindow' crates/slat-core/src` 无输出
- [x] `rg -n 'pub struct LayoutMemory|pub fn evaluate_placement|pub struct ContainerTree' crates/slat-core/src` 命中 core 类型
- [x] `cargo test -p slat-core -p slat-platform-api -p slat-daemon --lib` 全部 `test result: ok`
- [x] `cargo test --workspace` 退出 0
- [x] `./scripts/check` 退出 0
- [x] 旧测试身份已登记 test-ledger；独立提交，提交信息标注 `S3-02`

## Answer

- 实现 commit：`9046bddc`（S3-02: move tree, spine, floating classifier/geometry and generic LayoutMemory to slat-core）；评审修复 commit：`39bf6958`（legacy 不再重导出已迁出类型/函数，消费者改为直接引用 `slat_core`；新迁入 core 代码清除 park 呈现词汇）。
- 迁入 `slat-core`：`ContainerTree`/`ContainerNode` 与 spine helpers、`floating_classifier`/`FloatingClassificationCache`/`MaximizeWindowDisposition`、`floating_geometry`、泛型零呈现 `LayoutMemory<E: LayoutRecord, F>` 与 `LayoutRecord`/`LayoutEffect` 适配、几何容差/off-screen 计算、`PlacementOutcome`/`evaluate_placement`（基于 `compute_placement`）。API 保留呈现专属扩展 trait 与 `LayoutEffect` 呈现语义；旧测试随迁或保留 API 适配器测试，ledger 已登记。
- 验收输出：
  - `rg -n 'pub struct LayoutMemory|pub struct ContainerTree|pub struct FloatingClassificationCache|pub struct FloatingGeometry' crates/slat-platform-api/src/legacy` → 无输出（rc=1）。
  - `rg -n 'SnapshotProxy|ParkedRealWindow' crates/slat-core/src` → 无输出（rc=1）。
  - `rg -n 'pub struct LayoutMemory|pub fn evaluate_placement|pub struct ContainerTree' crates/slat-core/src` 命中：
    - `crates/slat-core/src/layout_memory.rs:107:pub struct LayoutMemory<E: LayoutRecord = Rect, F = ()> {`
    - `crates/slat-core/src/placement.rs:35:pub fn evaluate_placement(container_rect: Rect, constraints: SizeConstraints) -> PlacementOutcome {`
    - `crates/slat-core/src/tree/state.rs:7:pub struct ContainerTree {`
  - `cargo test -p slat-core -p slat-platform-api -p slat-daemon --lib` 在最终 workspace run 中通过（230 / 313 / 936，0 failed）；`cargo test --workspace` 退出 0；`./scripts/check` 退出 0。

### 最终验收（runtime commit `39bf6958`，worktree clean）

- `cargo test -p slat-core -p slat-engine --lib`：`test result: ok. 230 passed; 0 failed`（slat-core），`test result: ok. 57 passed; 0 failed`（slat-engine）。
- `cargo test --workspace`：退出 0；所有 `test result: ok`，0 failed（slat-core 230、slat-platform-api 313、slat-daemon 936、slat-engine 57、slat-config 99、slat-platform-macos 487、slat-system-probe 96 等）。
- `./scripts/check`：退出 0（`workspace checks passed`、`document contracts passed`、`14 hook test(s) passed.`）。
- 真机 `./scripts/real-machine-regression run --suite core --json`：run `20270101T142007-27787`，commit `39bf69582ff5a839eca78c6014dc15e483e279bc`，`dirty: false`，`18 PASS / 0 FAIL / 9 BLOCKED`（suite 状态 `BLOCKED`、退出码 3，与 `2bad9479` 基线 `20270101T025248-72443` 的 18 PASS / 0 FAIL / 9 BLOCKED 一致）。9 个 BLOCKED 为单显示器/单 user Space 环境限制（RM-FOCUS-002、RM-SPACE-002、RM-SPACE-003、RM-RULES-001/004/005、RM-DISPLAY-001/003/004），不写成 PASS。
