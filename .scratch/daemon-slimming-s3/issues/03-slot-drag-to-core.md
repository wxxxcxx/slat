# 03: SlotDragState 与纯 handle 几何迁入 core

Status: ready-for-agent
Blocked by: 02 - core 布局状态原语
Requires: none

**需要构建：** 把 `SlotDragState`、`SlotDragContext`、`SlotDragTarget`、`SlotDragWindowRect` 与纯 handle 几何（`source_slot_placement`、`handle_rect`、hover/occlusion 中纯部分）迁入 `slat-core`。core 不依赖 `InteractionPresentationSpec`：上下文只接收 handle 命中尺寸（`Size`），需要的地方由调用方拆出 `slot_drag_handle.hit_size`。API 保留 `SlotDragHandlePlacement` 呈现 DTO、可见区域/reveal 状态和依赖 `Window`/`ProcessId` 的 `hovered_tiled_window` 适配，并用 API 扩展 trait/helper 提供原有 `handle_placement(_for)` 兼容入口；更新 daemon、system probe、测试到 core 类型与 API 适配。旧测试随迁入 core 或在 API 保留适配器覆盖，路径变化登记 test-ledger；更新 `scripts/check-workspace`。保持 handle 位置、命中、目标排序与遮挡行为不变。

- [ ] `rg -n 'pub struct SlotDragState|pub struct SlotDragContext|pub fn handle_rect|pub fn source_slot_placement' crates/slat-platform-api/src/legacy` 无输出
- [ ] `rg -n 'pub struct SlotDragState' crates/slat-core/src` 命中
- [ ] `cargo test -p slat-core -p slat-platform-api -p slat-daemon --lib` 全部 `test result: ok`
- [ ] `cargo test --workspace` 退出 0
- [ ] `./scripts/check` 退出 0
- [ ] 旧测试身份已登记 test-ledger；独立提交，提交信息标注 `S3-03`
