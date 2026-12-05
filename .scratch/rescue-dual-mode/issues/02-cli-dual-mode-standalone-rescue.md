# 02: CLI 双模式 `spool rescue [--standalone]`、退出码、E2E 与文档同步

Status: ready-for-agent
Blocked by: 01-domain-ipc-daemon-rescue-contracts.md
Requires: rust-unit

**用户可见结果：** daemon 未运行时执行 `spool rescue` 自动回退到本地 standalone 模式跨所有 Space 拉回屏外标准窗口并标注 `[standalone]`；daemon 假死时可用 `spool rescue --standalone` 显式强救；RPC 超时/错误/权限不足/部分失败统一返回非 0 退出码且不误回退双写。

**依据：** `.scratch/rescue-dual-mode/spec.md`

## 要做的

1. 新增 `crates/spool-cli/src/commands/rescue.rs`（并在 `commands/mod.rs`、`commands/dispatch.rs`、`commands/daemon.rs` 接好）：
   - 实现 `parse_rescue_options(args: &[String]) -> Result<RescueCommand, String>`：支持无参、`--standalone`、`--help`/`-h`；重复或未知 flag 报错返回 `1`（不碰 daemon/桌面）。
   - 实现可测纯编排函数 `execute_rescue(args, call_daemon, run_standalone) -> RescueOutput`：
     - 默认模式用 30s 超时走 `RpcClient::call_classified(RPCMethod::Rescue)`；
     - 仅 `RpcCallError::is_daemon_unreachable()` 自动回退 `run_standalone`，先输出离线回退提示再输出 `[standalone] ...`；
     - `Timeout` / `Protocol` / 其他 `Connect`（如 `PermissionDenied`）绝不自动回退，报错并提示 `spool rescue --standalone`，退出码 `1`；
     - `response.success == false` 打印 `❌ Failed: ...`，退出码 `1`；
     - `--standalone` 跳过 `call_daemon`，直接跑 `run_standalone`，输出带 `[standalone]` 前缀，`Err(ReadError)` 打印 `❌ [standalone] {error}` 并返回 `1`。
   - `run_local_standalone_rescue()` 复用 `SystemDesktop::new()` + `SystemWindowWriter::new()` + 静默 `NoopDiagnostics` + `RestoreService::standalone_rescue()`；仅在 `#[cfg(debug_assertions)]` 下响应 `SPOOL_E2E_EMPTY_DESKTOP=1` 返回空 `RescueOutcome`。
   - `dispatch.rs` 将 `"rescue" => rescue(&args[1..])` 路由到新模块；从 `daemon.rs` 移除旧 `rescue()`，不改动 `toggle`/`reconcile`/`rpc`/`quit`。
2. 单测与 E2E：
   - 在 `crates/spool-cli/src/tests.rs` 覆盖全部参数解析、双模式自动回退、不回退（Timeout/Protocol/PermissionDenied）、`--standalone`、`AccessibilityDenied`、`response.success == false`、`--help` 分支，并同步更新 `help_lists_the_rule_recovery_commands_and_distinguishes_rescue`。
   - 更新 `scripts/test-e2e.py`：把 `["rescue"]` 从旧 `dead_env` + `Could not connect` 断言中拆出，补充离线回退（`SPOOL_E2E_EMPTY_DESKTOP=1`）、`--standalone`、未知参数与 fake UDS 返回 `success: false`（确认返回 1 且不回退）用例。
3. 文档同步：
   - 更新 `crates/spool-cli/src/commands/help.rs`、`README.md`、`docs/agents/command-flow.md`、`GLOSSARY.md` 中关于 `spool rescue` 的说明，准确描述双模式、`--standalone`、离线跨 Space 拉回离屏窗（不改 Space 归属）与 `rules undo` 的边界。
4. 真机验收清单（`待人工验收`，本票不执行真机）：
   - [ ] `待人工验收`（`RM-RESCUE-001` 扩展）：daemon 停止后执行 `spool rescue` 能自动进入 `[standalone]` 将当前与后台 Space 的屏外窗口拉回所属显示器可见区，不改变 Space 归属，且跳过最小化/隐藏/全屏窗。
   - [ ] `待人工验收`：`spool rescue --standalone` 在 daemon 运行/假死时不会误拉 Spool 自有 stand-in / proxy / underlay / overlay 窗口（顺带核实 `kCGWindowOwnerName` 与 CLI 进程 `SystemWindowWriter` 跨应用写入权限）。
   - [ ] `待人工验收`：daemon 处于暂停态（`spool toggle` 关平铺或 Stage Manager 暂停）时执行 `spool rescue` 能正常召回孤儿窗口且跳过 spool 已停放窗口。

## 验收标准

- `cargo test --workspace`、`./scripts/check`、`./scripts/test-fast`、`./scripts/test-contract`、`./scripts/test-e2e`、`./scripts/build`、`cargo check --release` 全绿。
- 未修改 `.scratch/rescue-dual-mode/spec.md` 与 `crates/spool-platform/`。
