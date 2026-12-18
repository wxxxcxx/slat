Status: ready-for-agent
Blocked by: none
Requires: window-maximize
Evidence: .scratch/window-maximize/evidence-01.json

# 01 - Switch Alt+Enter from Space-Level Monocle to Per-Window Maximize

## 目标

将 `Alt+Enter` 从 Space 级 Monocle（焦点跟随 handoff）改为单窗口最大化（支持平铺窗与标准浮窗、其余受管窗全部停车无替身、关闭/还原/激活其他停车窗/新窗到达时退出并按原序恢复、最大化期间平铺导航无操作），更新 ADR-0023 与全部确定性测试。

## 范围

1. **领域层（`spool-domain`）**：
   - 移除/收敛 `KnownSpaceState.monocle` 焦点跟随自动最大化逻辑（保留 `MaximizeState` 作为单窗口最大化状态，确保存储浮窗返回 frame 与全部停车窗返回信息）。
   - 更新或替换 `known_spaces/monocle.rs` 决策函数为单窗口最大化焦点响应规则（同目标/非标准窗/其他 Space → Keep；激活同 Space 其他被停车受管窗 → Exit）。
2. **引擎层（`spool-daemon`）**：
   - `engine_host/maximize/monocle.rs` 改写 `execute_maximize`：已最大化则 `exit_maximize_in_space` 返回 `Exited`；未最大化则取当前实时焦点标准窗（平铺窗或浮窗，替身先还原、受限窗居中）进入最大化并停车同 Space 其余受管窗（含其余浮窗与平铺窗，无替身），返回 `Entered`；无合格焦点返回 `NoFocusedWindow`/`Unsupported`。
   - 窗口关闭/隐藏移除 maximize target 时退出最大化并恢复所有停车窗口（按原 `window_chain` 顺序），不再自动最大化下一个窗口。
   - 新窗口加入当前正在最大化的 Space 时自动退出最大化并按原序平铺。
   - 焦点切到同 Space 其他被停车受管窗时自动退出最大化并恢复平铺。
   - 最大化期间平铺方向导航/交换/调比例命令返回无操作（不破坏最大化态）。
   - `hotkey_should_consume(Maximize)` 改为在 `system_focused_managed_window().is_some() || space_is_maximizing(space)` 时消费。
   - 更新 Toast 文案与 `docs/adr/0023-maximize-is-transient-per-space-state.md` Amendment。
3. **测试**：更新既有 Monocle/Maximize 确定性测试并补充浮窗最大化、关闭恢复原序、激活停车窗自动退出、新窗自动退出、导航无操作测试；跑通相关 crate 测试与 `./scripts/check`，落盘 `evidence-01.json`。

## 验收标准

- [ ] `Alt+Enter` 仅最大化当前活跃窗口（支持平铺窗与浮窗），其余受管窗全部停车无替身；再按或关闭后按原 `window_chain` 顺序完整恢复。
- [ ] 激活同 Space 停车窗或新窗加入自动退出最大化；切到弹窗/其他 Space 保持最大化；最大化期间平铺导航/交换无操作。
- [ ] `cargo test -p spool-domain -p spool-daemon` 与 `./scripts/check` 全绿。
