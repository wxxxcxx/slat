# 01: IPC 错误分类、Domain 独立/容错救援与 Daemon 暂停态放行

Status: ready-for-agent
Blocked by: 无
Requires: rust-unit

**用户可见结果：** daemon 处于暂停状态（关闭平铺或 Stage Manager 暂停）时，`spool rescue` 不再被拒绝或静默报无需救援，而是安全跳过已停放窗口并召回孤儿窗口；daemon 缺少 Accessibility 权限时 RPC 显式返回失败而非伪报 0 窗口；同时为 CLI 双模式补齐 `RpcClient::call_classified` 与 `RestoreService::standalone_rescue` 底层契约。

**依据：** `.scratch/rescue-dual-mode/spec.md`

## 要做的

1. `crates/spool-ipc/src/client.rs` 与 `crates/spool-ipc/src/lib.rs`：
   - 新增并导出 `pub enum RpcCallError { Connect(std::io::Error), Timeout(std::io::Error), Protocol(std::io::Error) }`，实现 `is_daemon_unreachable(&self) -> bool`（仅 `Connect(NotFound | ConnectionRefused)` 为 `true`）、`into_io_error(self) -> std::io::Error`、`Display`、`std::error::Error`。
   - 新增 `RpcClient::call_classified(&self, request: RPCRequest, timeout: Duration) -> Result<RPCResponse, RpcCallError>`（`WouldBlock | TimedOut` 归 `Timeout`，connect 失败归 `Connect`，其余读写与 JSON 序列化/反序列化/空响应归 `Protocol`），让现有 `RpcClient::call` 委托给它保持 100% 兼容。
   - 在 `crates/spool-ipc/tests/uds_transport.rs` 补齐 `NotFound`、`ConnectionRefused`（stale socket）、`Timeout`、`Protocol`（非法 JSON / 空响应）单测。
2. `crates/spool-domain/src/window/filter.rs`：
   - 新增 `pub const fn all_spaces_standard() -> Self { Self::new(false, true, Some(SizeKey::FLOOR_50), true) }`。
3. `crates/spool-domain/src/restore/`：
   - 在 `core/window.rs` 将 `is_worth_restoring` 与 `leave_alone_reason` 放宽为 `pub(in crate::restore)`；在 `core/write.rs` 新增 `pub(in crate::restore) fn refresh_missing_accessibility_facts(&self, window_id: WindowId, snapshot: LiveWindow) -> Option<LiveWindow>`。
   - 在 `service.rs` 新增 `pub fn try_orphan_rescue(&self, parked: impl Fn(WindowId) -> bool) -> Result<RescueOutcome, ReadError>`（枚举失败上报诊断并返回 `Err(error)`），令 `orphan_rescue` 委托给它保持兼容。
   - 在 `service.rs` 新增 `pub fn standalone_rescue(&self) -> Result<RescueOutcome, ReadError>`：使用 `all_spaces_standard()`；按 `app_name`（忽略大小写 `spool`/`spoolapp`/`spool app`）过滤 Spool 自有窗口后再计 `scanned`；对几何 `is_offscreen` 候选在缺少 AX 事实时调用 `refresh_missing_accessibility_facts` 并复查 `is_offscreen`；通过 `is_worth_restoring` 跳过最小化/隐藏/全屏/不可移动窗口（计入 `readable`，不计 `offscreen`）；对 `SpaceScope::Unreadable` 的离屏窗口计入 `offscreen += 1` 且不计 `moved`；可写离屏窗口按所属显示器居中 `RESCUE_SIZE` 写回。
   - 在 `crates/spool-domain/src/restore/tests/` 补齐单测覆盖：`try_orphan_rescue` 传播 `AccessibilityDenied`；`standalone_rescue` 跨 Space 拉回、排除 `spool`/`SpoolApp`、跳过最小化/隐藏/全屏/不可移动窗、对无 AX 事实的后台 Space 离屏窗补读并拉回、`SpaceScope::Unreadable` 计为未救回失败、`AccessibilityDenied` 向上返回 `Err`。
4. `crates/spool-daemon/`：
   - `rpc/admission.rs`：从 `rpc_blocked_while_paused` 移除 `RPCMethod::Rescue`，并将 `RPCMethod::Rescue` 加入 settling `Handle` 白名单。
   - `engine_host/startup.rs`：新增 `pub(crate) fn rescue_checked(&mut self) -> Result<RescueOutcome, ReadError>`（去掉 `!self.facts.effective_tiling_enabled()` 阻拦，保留 `!self.desktop_io_enabled`，调用 `try_orphan_rescue` 仍跳过 `self.spaces.parks_real_window`），令 `rescue()` 委托给它；不改 `start()`。
   - `rpc/dispatch.rs`：`RPCMethod::Rescue` 改调 `engine.rescue_checked()`，成功保持现有 5 字段载荷不变，失败返回 `RPCResponse::failure(request.id.clone(), error.to_string())`。
   - 更新 `tests/admission_and_status.rs`（`Rescue` 移到暂停态允许列表，新增 settling 白名单断言）与 `engine_host/tests/park/orphan_rescue.rs`（新增暂停态救援跳过 parked + 不重排 + 权限失败透传 RPC failure 用例）。

## 验收标准

- `cargo test -p spool-ipc -p spool-domain -p spool-daemon` 全绿。
- `./scripts/check` 全绿（含 `check-file-policy`、`fmt`、`clippy`、`check-ipc-schema`、`check-doc-contracts`）。
- 未修改 `crates/spool-cli/`、`crates/spool-platform/` 与 `.scratch/rescue-dual-mode/spec.md`。
