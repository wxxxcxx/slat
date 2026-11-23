# 02 — 命令路径：激活前确认可见 Space，跨 Space 时显式 switch_space

Status: ready-for-agent
Blocked by: 01
Requires: none

Type: task

## 目标

任何"把焦点交给某个窗口"的命令，在目标窗口不属于 Visible Space 时，
**显式调用 `SpaceSwitching::switch_space` 切过去，确认后再激活**；
目标本来就在 Visible Space 时行为与今天一致。这是 [spec §1/§2](../spec.md)
和 owner 决策 1 的实现。

## 背景

当前 `EngineCommandResult::Focused` / `ToggledFloating` 直接
`activate_window`（`crates/spool-daemon/src/engine_host.rs:446-466`、`:424-442`、
:2794-2798`）。macOS 会按被激活 App 的窗口分布自行切 Space——这既是用户报告
"跳回第一个 Space"的直接机制，也依赖一个用户可改的系统设置。

`switch_space_target`（`:1125-1181`）已经验证过正确序列：
`desktop.switch_space` → `Switched`/`Noop` → `engine.switch_space`
→ `adopt_space_if_needed` → `apply_layout_for` → `try_activate_focused_container`。
本票复用该序列，不发明新的切换方式。

## 范围

1. 在 `EngineHost` 增加一个共享的激活守卫（供 02/03 复用），形如
   `activate_in_visible_space(&mut self, window_id, origin)`：
   - 用 `DesktopReading::spaces_of_window` 读目标窗口实时归属；
   - 用一个 Visible Space 解析器（复用 `visible_spaces()` 的语义：
     先按目标/指针所在显示器，再退回 `active_space()`）；
   - `Err` / `None` / 空列表 / 不含 Visible Space → 按 `origin` 决定：
     命令路径**显式切换**；指针路径（03）**不激活**。
2. 命令路径接入：
   - `EngineCommandResult::Focused`（`:446-466`）与
     `EngineCommandResult::ToggledFloating`（`:424-442`）改走守卫。
   - 跨 Space：从 `desktop.displays()` 解析显示该 Space 的显示器
     （`current_space == Some(space)` 优先，否则 `spaces` 列表包含该 Space；
     多屏时活动显示器优先），解析不到 → 不激活 + 诊断。
   - 切换失败（`Unsupported`/`Failed`）→ 不激活、返回失败结果、记诊断。
3. 已确认切换后的三个激活点加守卫（不重复切换）：
   display focus（`:1231`；现在直接激活 candidate，不再按 split 展开，守卫同样适用）、
   容器 follow（`:1455`）、`try_activate_focused_container`（`:2788`）；
   实时归属不可读或与确认的 `space` 不符时不激活。
4. 诊断：仅新增"因 Space 边界放弃/切换激活"的事件，不增加每 tick 日志。

## 验收

- [ ] 目标窗口在 Visible Space：只激活，不调用 `switch_space`（与今天一致）。
- [ ] 目标窗口在不可见 Space：先 `switch_space`，确认成功后激活；
      激活调用发生在切换之后。
- [ ] `switch_space_outcome = Failed`/`Unsupported`：不激活，命令结果反映失败。
- [ ] 目标 Space 没有显示器承载：不激活 + 一条诊断。
- [ ] 实时 Space 读取失败：不激活 + 一条诊断。
- [ ] `cargo test -p spool-daemon` 通过。

## 测试

在 `crates/spool-daemon/src/engine_host/tests.rs` 扩展 `TestWorld`
（测试替身属于 `crates/`，由实现者按需添加）：

- 新增 `switch_space_requests: Vec<(SpaceId, DisplayId)>`，在
  `TestDesktop::switch_space` 里记录（现有实现只返回 outcome，不记录请求）。
- 用例 1：`spaces[target] = [8]`、可见 `space = 7`、`displays` 列出 Space 8 →
  命令后 `activated` 含目标，`switch_space_requests` 恰一条，且切换发生在激活之前。
- 用例 2：`switch_space_outcome = Failed` → `activated` 为空。
- 用例 3：目标在 `[7]`（可见）→ `activated` 含目标，`switch_space_requests` 为空。
- 用例 4：`fail_spaces_for = Some(target)` → `activated` 为空、有一条诊断。

## 不在范围

- 不改指针路径（03）。
- 不改 `check_and_update_focus`（04）。
- 不改 `switch_space` 的 2s 确认实现。
- 不做全屏特判（决策 3）。

## Answer

（未实现）
