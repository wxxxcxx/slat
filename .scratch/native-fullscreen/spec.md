# Native Fullscreen Commands (`enterFullscreen` / `exitFullscreen` / `toggleFullscreen`)

## 1. 背景与目标

`spool` 现有的 `maximize`（默认 `alt+enter`）是 Space 级 Monocle 模式，明确不触发 macOS 原生全屏（见 ADR-0023）。用户需要一组操作 **macOS 原生全屏** 的命令：

1. **进入全屏**（`enterFullscreen`）：使当前系统焦点窗口进入 macOS 原生全屏（独立 FullscreenApp Space）。
2. **退出全屏**（`exitFullscreen`）：使当前系统焦点窗口退出 macOS 原生全屏。
3. **切换全屏**（`toggleFullscreen`）：基于前两个原语组合——查询当前系统焦点窗口的全屏状态，已全屏则委托退出全屏，未全屏则委托进入全屏。
4. **默认快捷键**：将 `toggleFullscreen` 绑定到 `alt+shift+enter`。

## 2. 边界与非目标

- **不改变 Monocle / `maximize` 语义**：`alt+enter` 继续控制 Space 级 Monocle；对某窗口触发原生全屏时，不强制清除所在 Space 的 Monocle 标志（窗口离场进全屏 Space 后由既有 reconcile 自然收敛）。
- **不接管原生全屏 Space**：延续既有策略，原生全屏 Space 仍为 Visible 但非 Owned，不进平铺树、不布局、不画焦点环。
- **不做自定义全屏动画或伪全屏**：完全交由 macOS 原生全屏机制完成过渡。

## 3. 行为规格

### 3.1 目标窗口与作用范围

- **实时查询系统焦点窗口**：命令执行时实时查询当前系统焦点窗口，**不限于受 spool 平铺管理的窗口**。平铺窗、浮窗、被规则忽略的窗、以及当前已处于原生全屏 Space 中的窗口均在作用范围内。
- **替身 / 停车态窗口**：进入全屏时，若目标窗口处于替身/停车态（parked），必须先执行 reveal-first（还原真实窗口并激活，复用替身绿灯的 unpark + activate 链路），再触发进入全屏。
- **无焦点窗口**：若无法获取到当前焦点窗口，返回成功且 `outcome = "noFocusedWindow"`，无副作用。

### 3.2 原语语义与幂等性

- **`EnterFullscreen`**：
  - 若目标窗口已处于原生全屏（`is_full_screen == true`）：幂等 no-op，返回 `outcome = "alreadyFullscreen"`。
  - 若目标窗口未全屏：优先写 `AXFullScreen = true`；若写入失败（如属性不可写），在已确认当前 `is_full_screen == false` 的前提下，回退调用 `AXFullScreenButton` 的 `AXPress`。
  - 若写入与安全回退均失败或窗口不支持全屏（既不可写 `AXFullScreen` 也无可用 `AXFullScreenButton`）：返回 `outcome = "unsupported"`。
  - 触发成功返回 `outcome = "entered"`。
- **`ExitFullscreen`**：
  - 若目标窗口当前未处于原生全屏（`is_full_screen == false`）：幂等 no-op，返回 `outcome = "notFullscreen"`。
  - 若目标窗口已全屏：优先写 `AXFullScreen = false`；若写入失败，在已确认当前 `is_full_screen == true` 的前提下，回退调用 `AXFullScreenButton` 的 `AXPress`。
  - 若写入与安全回退均失败或窗口不支持全屏：返回 `outcome = "unsupported"`。
  - 触发成功返回 `outcome = "exited"`。
- **`ToggleFullscreen`**：
  - 必须基于 `EnterFullscreen` 与 `ExitFullscreen` 两个原语实现：先实时查询焦点窗口的 `is_full_screen` 状态，为 `true` 则委托 `ExitFullscreen`，为 `false` 则委托 `EnterFullscreen`；无焦点窗口时返回 `noFocusedWindow`。

### 3.3 暂停态与快捷键消费

- **平铺关闭与 Stage Manager 暂停**：原生全屏属于系统窗口动作、不依赖平铺树。当 `spool daemon toggle` 关闭平铺或 Stage Manager 暂停平铺时，三个全屏命令及对应快捷键**仍然放行**，避免用户进入全屏后无法通过快捷键退出。
- **快捷键事件消费（`hotkey_should_consume`）**：当存在实时焦点窗口时（含全屏 Space、浮窗、被规则忽略窗、平铺关闭态与 Stage Manager 暂停态），全屏相关快捷键应被消费，避免按键透传给前台应用。

### 3.4 三层接口契约

| 层级 | 进入全屏 | 退出全屏 | 切换全屏 |
|---|---|---|---|
| CLI | `spool action fullscreen enter` | `spool action fullscreen exit` | `spool action fullscreen toggle` |
| 配置 `action` | `enterFullscreen` | `exitFullscreen` | `toggleFullscreen` |
| RPC `method` | `enterFullscreen` | `exitFullscreen` | `toggleFullscreen` |
| 默认快捷键 | 无 | 无 | `alt+shift+enter` |

- RPC 成功响应体：`{"outcome": "<outcome>"}`，其中 `<outcome>` 取值集合为：`entered`、`exited`、`alreadyFullscreen`、`notFullscreen`、`noFocusedWindow`、`unsupported`。
- Swift IPC DTO 通过 `typeshare` 同步生成并通过 `./scripts/check-ipc-schema`。

## 4. 验证策略

- **确定性测试**：覆盖全部 6 种 outcome、`AXFullScreen` 主路径与状态校验后的 `AXFullScreenButton` 安全回退路径、替身/停车窗 reveal-first、Toggle 委托进入/退出、平铺关闭与 Stage Manager 暂停放行、Monocle 标志保留、CLI 参数解析、配置解析与默认绑定 `alt+shift+enter`、Swift IPC 协议一致性。
- **真机回归登记**：在 `docs/agents/real-machine-regression.md` 登记全屏命令与 `Alt+Shift+Enter` 真机验收项（标记 `待人工验收`）。
