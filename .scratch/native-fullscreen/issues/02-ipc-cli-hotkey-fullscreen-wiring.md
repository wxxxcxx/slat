Status: ready-for-agent
Blocked by: 01
Requires: native-fullscreen
Evidence: .scratch/native-fullscreen/evidence-02.json

# 02 - IPC, CLI, Hotkey (`Alt+Shift+Enter`) Wiring & Final Verification

## 目标

将 Ticket 01 实现的原生全屏引擎原语打通到 IPC/Swift 协议、daemon RPC 分发、快捷键路由与默认配置（`alt+shift+enter` → `toggleFullscreen`）、CLI（`spool action fullscreen enter|exit|toggle`），更新文档并完成全量确定性门禁验证。

## 范围

1. **IPC 与 Swift 协议（`spool-ipc` & `Sources/SpoolIPCClient`）**：
   - `RPCMethod` 新增 `EnterFullscreen`（`enterFullscreen`）、`ExitFullscreen`（`exitFullscreen`）、`ToggleFullscreen`（`toggleFullscreen`）。
   - 使用 `typeshare` 同步更新生成的 Swift 协议文件并通过 `./scripts/check-ipc-schema`。
2. **Daemon RPC 与快捷键（`spool-daemon`）**：
   - `rpc/admission`：三个方法走标准主线程超时，**不加入** `rpc_blocked_while_paused`（Stage Manager 暂停时放行）。
   - `rpc/dispatch`：分发至 `EngineCommand::{EnterFullscreen, ExitFullscreen, ToggleFullscreen}`，返回 `{"outcome": outcome.as_str()}`。
   - `hotkey_router` 与 `hotkey_should_consume`：接入三个动作；只要存在实时焦点窗口（含全屏 Space、浮窗、平铺关闭态与 Stage Manager 暂停态）即消费快捷键。
3. **配置与快捷键定义（`spool-domain` & `spool-config`）**：
   - `HotkeyAction` 新增 `EnterFullscreen`、`ExitFullscreen`、`ToggleFullscreen`（camelCase 解析与序列化）。
   - `default.toml` 新增默认绑定：`{ chord = "alt+shift+enter", action = "toggleFullscreen" }`。
4. **CLI（`spool-cli`）**：
   - `spool action fullscreen <enter|exit|toggle>` 子命令及帮助文案、RPC 转发。
5. **文档与真机回归登记**：
   - 更新 `docs/agents/command-flow.md` 与 `README.md` 默认快捷键表。
   - 在 `docs/agents/real-machine-regression.md` 登记原生全屏命令与 `Alt+Shift+Enter` 真机验收项（标记 `待人工验收`，保持未勾选）。

## 验收标准

- [ ] `spool action fullscreen enter|exit|toggle` CLI 解析与 RPC 调用正确；`default.toml` 包含 `alt+shift+enter` → `toggleFullscreen` 且无键位冲突。
- [ ] IPC/RPC/快捷键测试覆盖：三方法分发与 `outcome` 返回、Stage Manager 暂停态放行、全屏 Space / 非受管窗快捷键消费、配置解析与默认表校验。
- [ ] 文档已更新，真机回归项已登记为 `待人工验收`。
- [ ] 全量确定性验证全部通过：`cargo test --workspace`、`swift test --package-path .`、`./scripts/check`、`./scripts/test-fast`、`./scripts/test-contract`、`./scripts/test-e2e`、`./scripts/build`。
- [ ] 真机验收项（待人工验收）：普通平铺窗、替身窗、浮窗与已全屏窗上验证 `spool action fullscreen enter/exit/toggle` 与 `Alt+Shift+Enter`。
