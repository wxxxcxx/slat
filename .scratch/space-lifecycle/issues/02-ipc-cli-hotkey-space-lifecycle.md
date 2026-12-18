Status: ready-for-agent
Blocked by: 01
Requires: space-lifecycle
Evidence: .scratch/space-lifecycle/evidence-02.json

# 02 - IPC, CLI, Hotkeys (`ctrl+alt+n/backspace/[/]`), Docs & Final Verification

## 目标

将 Ticket 01 实现的 Space 生命周期原语打通到 IPC/Swift DTO、daemon RPC 分发与准入、快捷键配置与默认绑定、CLI 子命令、文档（含 ADR/风险记录）与双向真机回归项登记，完成全量确定性验证。

## 范围

1. **IPC 与 Swift 协议（`spool-ipc` & `Sources/SpoolIPCClient`）**：
   - `RPCMethod` 新增 `CreateSpace`（`createSpace`）、`DestroySpace`（`destroySpace`）、`MoveSpace`（`moveSpace`）。
   - 同步 `typeshare` 生成 Swift 协议并通过 `./scripts/check-ipc-schema`。
2. **配置与快捷键（`spool-domain` & `spool-config`）**：
   - `HotkeyAction` 新增 `CreateSpace`、`DestroySpace`、`MoveSpace`（支持 `direction`/`index`）。
   - `default.toml` 新增 4 条默认绑定：`ctrl+alt+n` → `createSpace`、`ctrl+alt+backspace` → `destroySpace`、`ctrl+alt+[` → `moveSpace(prev)`、`ctrl+alt+]` → `moveSpace(next)`；同步更新默认绑定数断言与契约文档。
3. **Daemon RPC 与快捷键路由（`spool-daemon`）**：
   - `rpc/admission`：30s 超时，暂停时拒绝（与 `SwitchSpace` 一致）。
   - `rpc/dispatch` & `rpc/parse` & `hotkey_router`：完成参数解析、分发与结构化 JSON 响应。
4. **CLI（`spool-cli`）**：
   - `spool action space create`、`spool action space destroy [current|<space-id>|<index>]`、`spool action space reorder <prev|next|<index>>`。
5. **文档与真机回归双向登记**：
   - 更新 `docs/agents/command-flow.md`、`README.md` 与 `docs/reference/macos-window-management-api-capabilities.md`（记录 macOS 27.0.1 SIP-on 实测结论：`WindowManager` AX `mc.spaces.add`/`AXRemoveDesktop` 与 `SLSMoveManagedSpaceToDisplayIndex`，并注明为 owner 明确要求及后续演进风险）。
   - 在 `docs/agents/real-machine-regression.md` 与 `scripts/real-machine-regression` 双向登记 `RM-SPACE-LIFECYCLE-001`（标 `待人工验收` 且保持未勾选）。
   - 落盘 `.scratch/space-lifecycle/evidence-02.json`。

## 验收标准

- [ ] CLI、RPC、Swift DTO、配置与 4 条默认快捷键全部打通并有确定性测试覆盖。
- [ ] 全量 7 条确定性验证命令全绿：`cargo test --workspace`、`swift test --package-path .`、`./scripts/check`、`./scripts/test-fast`、`./scripts/test-contract`、`./scripts/test-e2e`、`./scripts/build`。
- [ ] 真机验收项（待人工验收）：`RM-SPACE-LIFECYCLE-001` 双向登记完成。
