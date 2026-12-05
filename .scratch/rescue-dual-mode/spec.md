# 双模式 `spool rescue`（离线 standalone 救援 + 暂停态可用 + 真实退出码）

> **Status:** ready-for-agent
> **来源：** Item 146（owner 拍板：双模式 + `--standalone` + 覆盖所有 Space + 暂停态允许救援 + 真实退出码与权限报错）
> **前置阅读：** `docs/agents/command-flow.md`、`docs/agents/real-machine-regression.md`、`GLOSSARY.md`、`docs/adr/0032`、`docs/adr/0034`、`docs/adr/0035`

## 问题陈述

当前 `spool rescue` 存在四处严重缺口：
1. **强依赖运行中的 daemon**：`spool rescue` 是纯 Local IPC 命令。一旦 daemon 异常退出或崩溃后把窗口留在屏幕外，最需要救援的时候 `spool rescue` 只能打印连不上 daemon，无法拉回任何窗口。
2. **连接错误无法区分**：`RpcClient::call` 只返回 `std::io::Result<RPCResponse>`，调用方无法可靠区分「连不上 daemon（socket 不存在 / 连接被拒）」与「已连上但超时 / 协议错误」，且 CLI 侧 3 秒超时短于 daemon 侧 30 秒。
3. **daemon 暂停态静默失效**：当平铺关闭（`spool toggle`）或 Stage Manager 暂停时，`rpc_blocked_while_paused` 与 `EngineHost::rescue` 的 `effective_tiling_enabled()` 双重拦截，导致用户执行 `spool rescue` 被拒或静默打印 `Nothing to rescue`。
4. **错误与权限失败静默伪报成功**：连不上 daemon、`RPCResponse.success == false`、`ReadError::AccessibilityDenied` 都返回退出码 `0`，且 `orphan_rescue` 把权限不足吞成全 0，误报 `Nothing to rescue`。

## 解决方案

将 `spool rescue` 升级为**双模式救援命令**，保持与 `rules undo` 的职责边界（`rescue` 只把离屏窗口拉回其所属显示器可见区中央 `600×400`，**不改变窗口的 Space 归属**；还原规则导致的跨 Space 移动仍用 `rules undo`）：

1. **显式 IPC 错误分类（`spool-ipc`）**：
   - 新增 `RpcCallError { Connect(io::Error), Timeout(io::Error), Protocol(io::Error) }` 与 `RpcClient::call_classified(&self, request, timeout) -> Result<RPCResponse, RpcCallError>`（保留 `RpcClient::call` 兼容所有既有调用方）。
   - 仅 `Connect(NotFound | ConnectionRefused)` 判定为 `is_daemon_unreachable() == true`。
2. **Domain 容错救援与离线跨 Space 救援（`spool-domain`）**：
   - 新增 `WindowFilterOptions::all_spaces_standard() = WindowFilterOptions::new(false, true, Some(SizeKey::FLOOR_50), true)`。
   - `RestoreService::try_orphan_rescue(&self, parked) -> Result<RescueOutcome, ReadError>`：保留 daemon 侧跳过 `parked` 窗口逻辑，枚举失败（含 `ReadError::AccessibilityDenied`）不再吞成全 0，而是向上返回 `Err(error)`；保留 `orphan_rescue` 薄包装兼容既有调用方。
   - `RestoreService::standalone_rescue(&self) -> Result<RescueOutcome, ReadError>`：
     - 使用 `WindowFilterOptions::all_spaces_standard()` 跨所有 Space 枚举候选标准窗口；枚举失败（含 `AccessibilityDenied`）直接返回 `Err(error)`。
     - 按 `Window::app_name` 忽略大小写排除 Spool 自有进程窗口（`spool` / `spoolapp` / `spool app`），防止 standalone 进程（pid != daemon pid）误动 stand-in / proxy / underlay / overlay / drag handle。
     - 仅对几何判定 `is_offscreen` 的候选，当快照缺少 AX 事实时通过 `live_window_read_now` 补读；随后复用 `is_worth_restoring` 跳过最小化 / 隐藏 / 全屏 / 明确不可移动窗口（属于有意跳过，不计失败）。
     - 对可写离屏窗口按所属显示器（Owner Display）居中 `RESCUE_SIZE`（`600×400`）写回，不改 Space 归属；若离屏窗口的 Space 不可读，计入 `offscreen += 1` 且不计 `moved`（遵循失败可见原则，不静默报 `Nothing to rescue`）。
3. **Daemon 暂停态可用与错误透传（`spool-daemon`）**：
   - `rpc/admission.rs`：将 `RPCMethod::Rescue` 从 `rpc_blocked_while_paused` 移出，并加入 settling 放行白名单（`Handle`）。
   - `engine_host/startup.rs`：新增 `rescue_checked(&mut self) -> Result<RescueOutcome, ReadError>`，移除 `!self.facts.effective_tiling_enabled()` 阻拦（仅保留 `!self.desktop_io_enabled` 保护测试环境），仍跳过 `self.spaces.parks_real_window(window_id)` 且不触发 `retile_and_apply()`；**不改变 `start()` 的启动条件**。
   - `rpc/dispatch.rs`：`RPCMethod::Rescue` 调用 `engine.rescue_checked()`，成功保持现有 5 字段 JSON（`status`/`scanned`/`offscreen`/`moved`/`unreadable`），失败返回 `RPCResponse::failure(id, error.to_string())`（零 wire schema 变更）。
4. **CLI 双模式、`--standalone` 与真实退出码（`spool-cli`）**：
   - 独立模块 `crates/spool-cli/src/commands/rescue.rs`，支持 `spool rescue [--standalone] [--help|-h]`（重复/未知参数报错返回 `1`，不碰 daemon 或桌面）。
   - 默认模式：以 30s 超时调用 `call_classified(RPCMethod::Rescue)`：
     - 成功且 `response.success == true`：沿用 `RescueSummary::describe` 输出与退出码（`is_failure -> 1` else `0`）；
     - `response.success == false`：打印 `❌ Failed: ...` 并返回 `1`；
     - `err.is_daemon_unreachable()`（`NotFound | ConnectionRefused`）：打印离线回退提示并执行本地 standalone 救援，输出带 `[standalone]` 前缀，按真实结果返回 `0`/`1`；
     - `Timeout` / `Protocol` / 其他 `Connect`（如 `PermissionDenied`）：**绝不自动回退**（防与运行中 daemon 双写打架），明确报错并提示可手动执行 `spool rescue --standalone`，返回 `1`。
   - `--standalone` 模式：跳过 IPC 直接本地救援，输出带 `[standalone]` 前缀，`AccessibilityDenied` 明确报错并返回 `1`。
   - 仅在 `#[cfg(debug_assertions)]` 下支持 `SPOOL_E2E_EMPTY_DESKTOP=1` 跳过真实桌面 I/O，保证 `./scripts/test-e2e` 确定性且不干扰桌面、release 编译零告警零错误。
   - 仅修改 `rescue` 的退出码与行为，不改动同文件 `toggle` / `quit` 等其他命令的既有契约。

## 术语与文档同步

- 同步更新 `crates/spool-cli/src/commands/help.rs`、`README.md`、`docs/agents/command-flow.md`、`GLOSSARY.md`：准确说明双模式、`--standalone`、离线跨 Space 拉回离屏窗口（不改 Space 归属）以及与 `rules undo` 的分工。

## 非目标

- 不改 `spool toggle` / `spool quit` / `spool rpc` 等其他 CLI 命令的退出码或连接失败行为。
- 不修改 `EngineHost::start()` 的启动时 `effective_tiling_enabled()` 门禁。
- 不修改 `crates/spool-platform/`（直接复用现有 `SystemDesktop` 与 `SystemWindowWriter`）。
- 不在本 spec 的自动实现票中执行真机操作（真机验收单独登记为 `待人工验收`）。

## 票拆分

1. `issues/01-domain-ipc-daemon-rescue-contracts.md` — `spool-ipc` 错误分类、`spool-domain` 容错与 standalone 跨 Space 救援、`spool-daemon` 暂停态放行与权限错误透传。
2. `issues/02-cli-dual-mode-standalone-rescue.md` — `spool-cli` 双模式与 `--standalone`、真实退出码、`scripts/test-e2e.py` 与文档同步、真机待验收项登记。
