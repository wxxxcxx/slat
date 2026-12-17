# Ticket 02: `spool-daemon` 引入 `WindowIdentityRegistry` 边界收口

- Status: blocked
- Blocked by: 01-domain-logical-window-id
- Requires: none
- Evidence: none

## 目标

在 `spool-daemon` 中建立唯一的身份边界翻译官 `WindowIdentityRegistry`，移除 Ticket 01 的 1:1 透传适配，并将 `EngineHost` 内全部状态按「领域态（`LogicalWindowId`）」与「表面态（`SurfaceId`）」彻底划清，保持现有运行时行为 100% 不变。

## 范围

1. 新增 `WindowIdentityRegistry` 模块（独立干净结构，≤300 行）：
   - 单调递增分配 `LogicalWindowId`（从 1 开始）。
   - 维护双向绑定：`LogicalWindowId -> LogicalWindowBinding { active_surface: SurfaceId, pid: ProcessId, tab_group_hash: Option<u64> }` 与 `SurfaceId -> LogicalWindowId`。
   - 维护 `retired_surfaces: BTreeMap<SurfaceId, RetiredSurface>`（记录刚被替换下线的旧表面及所属 `LogicalWindowId`，供 Ticket 03/04 防误杀）。
   - 提供核心纯方法：`resolve_or_register(surface, pid)`、`logical_id_for_surface(surface)`、`active_surface(logical_id)`、`rebind_surface(logical_id, new_surface)`、`is_retired_surface(surface)`、`remove_logical(logical_id)`、`purge_expired_retired(now)`。
2. `EngineHost` 状态归属收口：
   - 领域/呈现态改用 `LogicalWindowId`：`focus_guard.last_focus_event`、`slot_drag`、`slot_drag_hover`、`slot_handle_hovered`、`pending_maximize_standin_settle`、`pending_maximize_cover_landings`、`standin_space`、`controls`、`control_grace`、`standin_host::managed`、`frame_animator.stand_ins`、`native_anim`、`rule_ledgers`（除按 `ProcessId` 索引处的值改为 `LogicalWindowId`）。
   - 表面态保持 `SurfaceId`：`session_poll`、`echo_ledger`、`appeared_write_confirmations`、`frame_animator.animations`、`ProxyRegistry`、`liveness` 查询、`WindowSnapshot` 交互。
3. IPC / RPC / Dump 边界适配：
   - `dump`、`rules::explain` 输出 `window_id: u32` 时通过 `registry.active_surface(logical_id)` 转为当前活跃 `CGWindowID`。
   - RPC 入参 `windowId`（如 `rulesUndo`）通过 `registry.logical_id_for_surface(SurfaceId(raw))` 解析。
4. 彻底删除 Ticket 01 的 1:1 透传过渡函数。

## 不做

- 本票不接入 `AXTabGroup` 或 SkyLight 1325/1326 信号（暂不触发跨表面 `rebind_surface`，仅通过单元测试验证 `WindowIdentityRegistry` 的 `rebind_surface` 语义）。
- 不修改 `spool-platform` 与 `spool-ipc`。

## 验收标准

- [ ] `WindowIdentityRegistry` 单元测试覆盖：分配、查表、双向 `rebind_surface`、旧表面标记 retired、逻辑窗口移除清理、过期 retired 清理。
- [ ] Ticket 01 的 1:1 透传过渡代码已全部清除，所有 `SurfaceId <-> LogicalWindowId` 转换均经过 `WindowIdentityRegistry`。
- [ ] `EngineHost` 全部领域态与表面态划分清晰，所有现有 daemon 单测与集成测试全部通过。
- [ ] `cargo test`、`cargo clippy --all-targets`、`scripts/check-workspace` 全绿，符合行数与 lint 规范。
