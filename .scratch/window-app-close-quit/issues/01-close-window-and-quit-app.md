Status: ready-for-agent
Blocked by: none
Requires: window-app-close-quit
Evidence: .scratch/window-app-close-quit/evidence-01.json

# 01 - Close Window (`alt+w`) & Quit App (`alt+q`) End-to-End Implementation

## 目标

实现 `closeWindow`（`alt+w`）与 `quitApp`（`alt+q`）全链路（Domain、Platform、Daemon Engine/RPC/Hotkey、IPC/Swift DTO、Config、CLI、文档与全量确定性验收）。

## 范围

1. **领域层（`spool-domain`）**：
   - `EngineCommand` 新增 `CloseWindow`、`QuitApp`。
   - 新增 `CloseWindowOutcome { Closed, NoFocusedWindow, Unsupported }` 与 `QuitAppOutcome { Terminated, NoFrontmostApp, Protected, Unsupported }` 及 `as_str()`。
   - `EngineCommandResult` 新增对应变体；`HotkeyAction` 新增 `CloseWindow`（`closeWindow`）、`QuitApp`（`quitApp`）。
   - `WindowReader` 扩展获取前台应用信息（pid + 可选 bundle id）；`WindowWriter` 扩展 `terminate_application(pid)`（带默认 `Platform` 错误实现及全部包装器转发）。
2. **平台层（`spool-platform`）**：
   - 透出 `frontmost_application()`（pid + bundle id，基于 `NSWorkspace.frontmostApplication`）。
   - 实现 `terminate_application(pid)`（基于 `NSRunningApplication::runningApplicationWithProcessIdentifier` + `terminate()`）。
3. **引擎 / RPC / 快捷键 / IPC / CLI / 配置**：
   - `EngineHost` 实现 `execute_close_window`（复用 `writer.close`，替身窗先 reveal-first）与 `execute_quit_app`（保护 Finder、daemon 自身与 SpoolApp）。
   - `RPCMethod` 新增 `CloseWindow` / `QuitApp` 并更新 typeshare Swift 文件。
   - `rpc/admission` 不阻止暂停态；`hotkey_should_consume` 在有焦点窗/前台应用时消费。
   - `default.toml` 新增 `alt+w -> closeWindow`、`alt+q -> quitApp`（同步更新既有默认绑定数量测试断言）。
   - `spool-cli` 新增 `spool action close-window` 与 `spool action quit-app`。
   - 更新 `docs/agents/command-flow.md`、`README.md` 与 `docs/agents/real-machine-regression.md`（登记 `待人工验收`）。

## 验收标准

- [ ] `closeWindow` 与 `quitApp` 全链路实现，无合成按键依赖；Finder 与 spool 自身受保护返回 `protected`。
- [ ] 确定性测试覆盖全部 outcome、替身窗 reveal-first、无窗口前台应用退出、平铺关闭与 Stage Manager 暂停放行、默认键位与 CLI 解析。
- [ ] 全量确定性验证全部通过：`cargo test --workspace`、`swift test --package-path .`、`./scripts/check`、`./scripts/test-fast`、`./scripts/test-contract`、`./scripts/test-e2e`、`./scripts/build`。
- [ ] 真机验收项（待人工验收）：普通窗/替身窗/全屏窗验证 `alt+w`，普通应用/无窗口应用/Finder/SpoolApp 验证 `alt+q`。
