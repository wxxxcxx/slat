# 02: core 布局状态原语（tree/spine/floating/floating_geometry/LayoutMemory/placement）

Status: ready-for-agent
Blocked by: 01 - 配置与键位值类型/解析迁入 core
Requires: none

**需要构建：** 把 `legacy/tree` 与 `legacy/chain/spine`、`legacy/floating` 的纯分类器/分类缓存、`legacy/floating_geometry.rs` 全部迁入 `slat-core`；在 core 新增零呈现的泛型 `LayoutMemory<E: LayoutRecord, F>`（保存泛型布局记录/事实负载、window facts、失配重试、compositor 确认、pending landing 等纯状态机；`LayoutRecord` 只暴露 `frame`/`visible_rect`/`hides_real_window`/`reanchor_offscreen` 几何语义，core 不出现 SnapshotProxy/ParkedRealWindow/proxied/accommodated/standin/park 词汇）；把容差常量、`rectangles_within_tolerance`、`calculate_offscreen_rect` 与纯 `PlacementOutcome`/`evaluate_placement`（以 `compute_placement` 为准，返回 Normal/Centered/BelowMinimum 纯几何）放入 core。API 为 `LayoutEffect` 实现 `LayoutRecord`，用 API 扩展 trait 保留 `has_standin_proxy`/`projected_snapshot_target`/`record_resident_proxy` 等呈现专属投影，并把布局 pass、known_spaces、daemon 的 memory 访问改为 core 泛型类型+扩展方法（API 内可用本地类型别名，不把 `LayoutMemory` 结构体留在 legacy）。`LiveWindow` 依赖的分类/最大化适配保留在 API（作为 core 纯分类的适配器）。旧测试随迁入 core 或保留在 API 覆盖适配器，路径变化登记 test-ledger；更新 `scripts/check-workspace`。保持所有既有行为/数值不变。

- [ ] `rg -n 'pub struct LayoutMemory|pub struct ContainerTree|pub struct FloatingClassificationCache|pub struct FloatingGeometry' crates/slat-platform-api/src/legacy` 无输出
- [ ] `rg -n 'SnapshotProxy|ParkedRealWindow' crates/slat-core/src` 无输出
- [ ] `rg -n 'pub struct LayoutMemory|pub fn evaluate_placement|pub struct ContainerTree' crates/slat-core/src` 命中 core 类型
- [ ] `cargo test -p slat-core -p slat-platform-api -p slat-daemon --lib` 全部 `test result: ok`
- [ ] `cargo test --workspace` 退出 0
- [ ] `./scripts/check` 退出 0
- [ ] 旧测试身份已登记 test-ledger；独立提交，提交信息标注 `S3-02`
