# 06: KnownSpaces 状态机迁入 core

Status: ready-for-agent
Blocked by: 02 - core 布局状态原语, 04 - 删除旧放置状态机
Requires: none

**需要构建：** 把 `legacy/known_spaces` 的 `KnownSpaces`、`KnownSpaceState`、`KnownSpaceView`、Maximize 状态/结果、查询/迁移/比例/顺序/焦点命令/monocle 决策与 live-window reconcile 纯状态机迁入 `slat-core`，使用 core 的 `ContainerTree`、`FloatingClassificationCache`、`LayoutConfig` 与泛型 `LayoutMemory<E: LayoutRecord, F>`；core 不出现 park/proxy/standin/SnapshotProxy/ParkedRealWindow 等呈现词汇，Maximize 状态不保存 `target_was_parked`/`target_was_proxy` 呈现标记（API 从泛型记录解释）。`LiveWindow` 通过 core 纯事实 trait 实现接入（API 为 `LiveWindow` 实现）；依赖 `DiagnosticsReporting`/`StandInPresenter`/`WindowReading`/`WindowWriting` 的布局桥接方法放 API 扩展 trait；API/daemon/probe 用本地类型别名固定 `LayoutEffect`/`WindowLimits`。删除 `legacy/mod.rs` 中 KnownSpaces 相关导出，更新所有消费者与 `scripts/check-workspace`。旧测试随迁入 core（保持测试名；路径变化登记 test-ledger），补齐 core 纯状态测试。保持所有链/比例/浮动/Maximize/规则覆盖/焦点/迁移行为不变。

- [ ] `rg -n 'pub struct KnownSpaces|pub struct LayoutMemory|pub enum WindowTileState|pub fn evaluate_window_state' crates/slat-platform-api/src/legacy` 无输出
- [ ] `rg -n 'pub struct KnownSpaces' crates/slat-core/src` 命中
- [ ] `rg -n 'SnapshotProxy|ParkedRealWindow' crates/slat-core/src` 无输出
- [ ] `rg -ni 'park|proxy|standin' crates/slat-core/src/known_spaces crates/slat-core/src/layout_memory.rs` 无匹配（新迁入 core 代码不携带呈现词汇）
- [ ] `cargo test -p slat-core -p slat-engine --lib` 全部 `test result: ok`
- [ ] `cargo test --workspace` 退出 0
- [ ] `./scripts/check` 退出 0
- [ ] 旧测试身份已登记 test-ledger；独立提交，提交信息标注 `S3-06`
