# 03: SlotDragState 与纯 handle 几何迁入 core

Status: resolved
Blocked by: 02 - core 布局状态原语
Requires: none

**需要构建：** 把 `SlotDragState`、`SlotDragContext`、`SlotDragTarget`、`SlotDragWindowRect` 与纯 handle 几何（`source_slot_placement`、`handle_rect`、hover/occlusion 中纯部分）迁入 `slat-core`。core 不依赖 `InteractionPresentationSpec`：上下文只接收 handle 命中尺寸（`Size`），需要的地方由调用方拆出 `slot_drag_handle.hit_size`。API 保留 `SlotDragHandlePlacement` 呈现 DTO、可见区域/reveal 状态和依赖 `Window`/`ProcessId` 的 `hovered_tiled_window` 适配，并用 API 扩展 trait/helper 提供原有 `handle_placement(_for)` 兼容入口；更新 daemon、system probe、测试到 core 类型与 API 适配。旧测试随迁入 core 或在 API 保留适配器覆盖，路径变化登记 test-ledger；更新 `scripts/check-workspace`。保持 handle 位置、命中、目标排序与遮挡行为不变。

- [x] `rg -n 'pub struct SlotDragState|pub struct SlotDragContext|pub fn handle_rect|pub fn source_slot_placement' crates/slat-platform-api/src/legacy` 无输出
- [x] `rg -n 'pub struct SlotDragState' crates/slat-core/src` 命中
- [x] `cargo test -p slat-core -p slat-platform-api -p slat-daemon --lib` 全部 `test result: ok`
- [x] `cargo test --workspace` 退出 0
- [x] `./scripts/check` 退出 0
- [x] 旧测试身份已登记 test-ledger；独立提交，提交信息标注 `S3-03`

## Answer

- 实现 commit：`65296d1c`（S3-03: move Slot Drag state and pure handle geometry to slat-core）；评审修复 commit：`39bf6958`（消费者改为直接从 `slat_core` 导入）。
- 迁入 `slat-core`：`SlotDragState`、`SlotDragContext`、`SlotDragTarget`、`SlotDragWindowRect` 与纯 handle 几何（`source_slot_placement`、`handle_rect`、纯 hover/occlusion 逻辑）。core 不依赖 `InteractionPresentationSpec`，上下文使用 `Size` 命中尺寸；API 保留 `SlotDragHandlePlacement` DTO、可见区域/reveal 状态与 `Window`/`ProcessId` hover 适配及兼容 helper；旧测试身份与路径迁移已登记 test-ledger。
- 验收输出：
  - `rg -n 'pub struct SlotDragState|pub struct SlotDragContext|pub fn handle_rect|pub fn source_slot_placement' crates/slat-platform-api/src/legacy` → 无输出（rc=1）。
  - `rg -n 'pub struct SlotDragState' crates/slat-core/src` 命中 `crates/slat-core/src/slot_drag/state.rs:10:pub struct SlotDragState {`。
  - `cargo test -p slat-core -p slat-platform-api -p slat-daemon --lib` 在最终 workspace run 中通过（230 / 313 / 936，0 failed）；`cargo test --workspace` 退出 0；`./scripts/check` 退出 0。

### 最终验收（runtime commit `39bf6958`，worktree clean）

- `cargo test -p slat-core -p slat-engine --lib`：`test result: ok. 230 passed; 0 failed`（slat-core），`test result: ok. 57 passed; 0 failed`（slat-engine）。
- `cargo test --workspace`：退出 0；所有 `test result: ok`，0 failed（slat-core 230、slat-platform-api 313、slat-daemon 936、slat-engine 57、slat-config 99、slat-platform-macos 487、slat-system-probe 96 等）。
- `./scripts/check`：退出 0（`workspace checks passed`、`document contracts passed`、`14 hook test(s) passed.`）。
- 真机 `./scripts/real-machine-regression run --suite core --json`：run `20270101T142007-27787`，commit `39bf69582ff5a839eca78c6014dc15e483e279bc`，`dirty: false`，`18 PASS / 0 FAIL / 9 BLOCKED`（suite 状态 `BLOCKED`、退出码 3，与 `2bad9479` 基线 `20270101T025248-72443` 的 18 PASS / 0 FAIL / 9 BLOCKED 一致）。9 个 BLOCKED 为单显示器/单 user Space 环境限制（RM-FOCUS-002、RM-SPACE-002、RM-SPACE-003、RM-RULES-001/004/005、RM-DISPLAY-001/003/004），不写成 PASS。
