Status: ready-for-agent
Blocked by: none
Requires: native-fullscreen
Evidence: .scratch/native-fullscreen/evidence-01.json

# 01 - Platform, Domain & EngineHost Native Fullscreen Primitives

## 目标

在平台层、领域层与 daemon 引擎层实现原生全屏的三个底层命令原语（`EnterFullscreen`、`ExitFullscreen`、`ToggleFullscreen`），含安全回退、替身窗 reveal-first、幂等语义与全套确定性单元测试。

## 范围

1. **领域层（`spool-domain`）**：
   - 扩展 `EngineCommand`：`EnterFullscreen`、`ExitFullscreen`、`ToggleFullscreen`。
   - 新增 `FullscreenOutcome`（`Entered`、`Exited`、`AlreadyFullscreen`、`NotFullscreen`、`NoFocusedWindow`、`Unsupported`）及 `as_str()`（camelCase）。
   - 扩展 `EngineCommandResult::Fullscreen { outcome: FullscreenOutcome }`。
   - 扩展 `WindowWriter` trait：`exit_fullscreen(&self, window: SurfaceId) -> Result<(), WindowWriteError>`（带默认 `Platform` 错误实现，并在所有包装器/转发层补齐转发）。
2. **平台层（`spool-platform`）**：
   - Accessibility 控件写入支持设置 `AXFullScreen` 为 `true`（进入）与 `false`（退出）。
   - `SystemWindowWriter` 实现 `exit_fullscreen`，写后触发 `Inventory` 快照失效。
3. **引擎层（`spool-daemon`）**：
   - 实现 `execute_enter_fullscreen`、`execute_exit_fullscreen` 与 `execute_toggle_fullscreen`：
     - 实时查询系统焦点窗口（不限于平铺树/浮层，覆盖已在全屏 Space、浮窗、规则忽略窗）；无焦点返回 `NoFocusedWindow`。
     - `ToggleFullscreen` 根据焦点窗实时 `is_full_screen` 委托给 `ExitFullscreen` 或 `EnterFullscreen`。
     - `EnterFullscreen` 幂等判断（已全屏返回 `AlreadyFullscreen`）；若目标处于替身/停车态，先 reveal-first（unpark + activate）再触发全屏。
     - `ExitFullscreen` 幂等判断（未全屏返回 `NotFullscreen`）。
     - 写 `AXFullScreen` 失败时，仅在已确认当前 `is_full_screen` 与目标状态相反的前提下回退 `press_fullscreen_button`；均失败返回 `Unsupported`。
     - 不依赖 `effective_tiling_enabled`（关闭平铺时仍可执行），不清除 Space 的 Monocle 标志。

## 验收标准

- [ ] `EnterFullscreen` / `ExitFullscreen` / `ToggleFullscreen` 在 `spool-domain`、`spool-platform`、`spool-daemon` 完整实现，`ToggleFullscreen` 严格委托前两个原语。
- [ ] 确定性测试覆盖：6 种 outcome、主路径写 `AXFullScreen`、`AXFullScreen` 失败后的安全 `AXFullScreenButton` 回退（含状态一致时不误触发回退）、替身/停车窗 reveal-first、平铺关闭时仍可执行、Monocle 标志不受影响。
- [ ] 相关 crate 测试通过（`cargo test -p spool-domain -p spool-platform -p spool-daemon`）且 `./scripts/check` 通过（无 clippy/文件长度/行宽违规）。
