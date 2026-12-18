# Close Window & Quit App Commands (`closeWindow` / `quitApp`)

## 1. 背景与目标

为 `spool` 新增两个系统级窗口/应用控制命令，并绑定默认快捷键：

1. **关闭窗口**（`closeWindow`，默认 `alt+w`）：关闭当前系统实时焦点窗口（通过原生 `AXCloseButton` `AXPress`，不依赖合成键盘事件，避免被应用内自定义快捷键或输入法干扰）。
2. **退出应用**（`quitApp`，默认 `alt+q`）：优雅退出当前前台应用（`NSRunningApplication::terminate()`，与 `spool daemon quit` 语义隔离）。

## 2. 边界与非目标

- **不使用合成按键（`CGEvent` `Cmd+W` / `Cmd+Q`）**：经架构确认，macOS 上不存在稳定、通用且不依赖快捷键映射或本地化菜单文案的「仅关当前标签页」原生 API；`closeWindow` 明确采用 `AXCloseButton`（复用平台层已有 `WindowWriter::close`），`quitApp` 明确采用 `NSRunningApplication::terminate()`。
- **不与 daemon 退出混淆**：既有 `spool daemon quit`、`RPCMethod::Quit`、`HotkeyAction::Quit`（默认 `ctrl+alt+shift+cmd+q`）保持不变，专指退出 `spool` daemon。
- **防误杀保护**：`quitApp` 拒绝退出 Finder（`com.apple.finder`）及 `spool` / `SpoolApp` 自身进程（按 pid 与 bundle identifier 双向保护），返回 `protected`。

## 3. 行为规格

### 3.1 `closeWindow`（`alt+w`）

- **目标定位**：实时查询系统焦点窗口（`desktop.focused_window_now()`），不限于平铺树/浮层（覆盖平铺窗、浮窗、规则忽略窗、原生全屏窗）。无焦点窗口返回 `outcome = "noFocusedWindow"`。
- **替身 / 停车态窗口**：若目标窗口处于替身/停车态，先执行 reveal-first（`unpark_interactive` + `writer.activate`），再调用 `writer.close(surface)`。
- **执行与返回**：
  - `!desktop_io_enabled` → `unsupported`；
  - `writer.close(surface)` 成功 → `closed`；
  - 窗口无可用 `AXCloseButton` 或关闭失败 → `unsupported`。

### 3.2 `quitApp`（`alt+q`）

- **目标定位**：实时查询当前前台应用（`NSWorkspace.sharedWorkspace.frontmostApplication`），不依赖是否存在可见窗口（菜单栏聚焦但无窗口的应用也可退出）。无前台应用返回 `outcome = "noFrontmostApp"`。
- **安全保护**：若前台应用为当前 daemon 自身 pid、`SpoolApp`（bundle id 含 spool）或 Finder（`com.apple.finder`），拒绝退出并返回 `outcome = "protected"`。
- **执行与返回**：
  - `!desktop_io_enabled` → `unsupported`；
  - 调用 `NSRunningApplication::terminate()`（优雅退出，未保存文档由应用正常弹确认框）：成功返回 `terminated`，失败返回 `unsupported`。

### 3.3 暂停态与快捷键消费

- 平铺关闭（`spool daemon toggle`）与 Stage Manager 暂停时**仍然放行** `closeWindow`、`quitApp` 及对应快捷键。
- `hotkey_should_consume`：
  - `CloseWindow`：存在实时焦点窗口时消费；
  - `QuitApp`：存在前台应用时消费。

### 3.4 三层接口契约

| 层级 | 关闭窗口 | 退出应用 |
|---|---|---|
| CLI | `spool action close-window` | `spool action quit-app` |
| 配置 `action` | `closeWindow` | `quitApp` |
| RPC `method` | `closeWindow` | `quitApp` |
| 默认快捷键 | `alt+w` | `alt+q` |

- RPC 成功响应体：`{"outcome": "<outcome>"}`：
  - `closeWindow`：`closed`、`noFocusedWindow`、`unsupported`
  - `quitApp`：`terminated`、`noFrontmostApp`、`protected`、`unsupported`
- Swift IPC DTO 通过 `typeshare` 同步生成并通过 `./scripts/check-ipc-schema`。

## 4. 验证策略

- **确定性测试**：覆盖全部 outcome、替身窗 reveal-first、Finder/spool 自身防误杀保护、无窗口前台应用退出、平铺关闭与 Stage Manager 暂停放行、快捷键消费与默认绑定（`alt+w` / `alt+q`）、CLI 解析与 Swift IPC 协议一致性。
- **真机回归登记**：在 `docs/agents/real-machine-regression.md` 登记 `alt+w` / `alt+q` 真机验收项（标记 `待人工验收`）。
