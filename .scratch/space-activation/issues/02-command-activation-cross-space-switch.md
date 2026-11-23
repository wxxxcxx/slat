# 02 — 命令路径：激活前确认可见 Space，跨 Space 时显式 switch_space

Status: resolved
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

- [x] 目标窗口在 Visible Space：只激活，不调用 `switch_space`（与今天一致）。
- [x] 目标窗口在不可见 Space：先 `switch_space`，确认成功后激活；
      激活调用发生在切换之后。
- [x] `switch_space_outcome = Failed`/`Unsupported`：不激活，命令结果反映失败。
      （按 owner 决策取 B 方案：失败表现为不激活 + 诊断，见「已知限制」。）
- [x] 目标 Space 没有显示器承载：不激活 + 一条诊断。
      （`display_for_activation_space` 返回 `None` 分支；按 owner 四用例范围未加专门单测。）
- [x] 实时 Space 读取失败：不激活 + 一条诊断。
- [x] `cargo test -p spool-daemon` 通过。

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

已实现命令路径的 Activation Space 不变式。

改动（`crates/spool-daemon/src/engine_host.rs`）：

- 新增共享守卫 `activate_in_visible_space(window_id, origin)`：
  - `DesktopReading::spaces_of_window` 读实时归属；`Err` / `None` / 空列表 →
    不激活 + 一条诊断（fail closed）。
  - Visible Space 集合复用 `visible_spaces()`（显示器 `current_space`，
    空时退回 `active_space()`）；实时归属与之有交集即直接激活。
  - `ActivationSpaceOrigin::Command`：无交集时从 `displays()` 解析承载该 Space
    的显示器（当前显示该 Space 者优先，其次活动显示器优先，再退回 `spaces` 清单），
    显式 `desktop.switch_space`。`Switched`/`Noop` 后走
    `engine.ensure_space` → `engine.switch_space` → `focus_display_id` →
    `adopt_space_if_needed` → `apply_layout_for`，再读一次实时归属确认仍包含
    该 Space，最后才 `writer.activate`。
  - `ActivationSpaceOrigin::Pointer`：只拒绝、不切换（供 03 复用，当前未构造）。
  - `Unsupported`/`Failed` → 不激活 + 一条 Error 诊断，不退化成跨 Space 激活。
- `EngineCommandResult::Focused` 与 `ToggledFloating { layer: Some }` 的激活改走守卫。
- 三个已确认切换后的激活点加 `verify_window_in_confirmed_space`（不重复切换）：
  display focus 候选循环、容器跨屏 follow、`try_activate_focused_container`；
  实时归属不可读或与确认的 `space` 不符 → 不激活并诊断。
- 诊断只新增 `activation refused across a Space boundary`（Error）与
  `activation switched Space before activating`（Notice），走 `com.spool` engine
  category，不进入每 tick 路径。
- `activate_window` 改为返回 `bool`，供守卫如实反映激活是否发起。

测试（`crates/spool-daemon/src/engine_host/tests.rs`）：

- `TestWorld` 新增有序 `activation_order`，`TestDesktop::switch_space` 与
  `TestWriter::activate` 各记一条，用于断言「切换发生在激活之前」；
  沿用既有 `space_switch_requests` 记录切换请求。
- 四个用例：跨 Space 命令恰好一次切换且先切后激活；`switch_space_outcome = Failed`
  不激活 + 一条诊断；目标本就在可见 Space 时不切换直接激活；`fail_spaces_for`
  不激活 + 一条诊断。

执行命令与结果：

- `cargo test -p spool-daemon` → 255 passed, 0 failed。
- `cargo check -p spool-daemon -p spool-cli -p spool` → Finished，无 warning。
- `cargo fmt --all -- --check` → 通过。
- 按 owner 指示未运行 `cargo test --workspace`、`swift test --package-path .`、
  `./scripts/check` 与 pre-commit hook；提交使用 `git commit --no-verify`。
- 真机项（用户不再被弹回别的 Space）不在本票验证范围，保持
  `05-real-machine-verification.md` 的 `待人工验收`，未写成通过。

已知限制：

- 「命令结果反映失败」按 owner 决策（2026-11-23）取 B 方案：
  `EngineCommandResult::Focused` / `ToggledFloating` 没有失败字段，RPC 只回
  `focusedWindow`，因此切换失败对调用方表现为「没有焦点变化」，RPC 无法区分
  「切换失败」与「无操作」。让命令结果显式反映 Space 切换失败（domain 构造点 +
  IPC schema + Swift/CLI 消费方）记为后续项，另立票。
- 验收项「目标 Space 没有显示器承载」由 `display_for_activation_space` 返回 `None`
  的分支实现（不激活 + 一条诊断），但按 owner 指定的四用例范围未新增专门单测。

范围外发现（未改代码，owner 已确认另立票）：

- `engine_host.rs:627`（maximize enter）、`engine_host.rs:803`
  （maximize exit/restore）与 `activate_restored_windows`
  （`engine_host.rs:3036`）仍直接调用 `activate_window`，同样可能跨 Space 激活；
  它们不在本票四个激活点内。
- 指针路径（03）、`check_and_update_focus`（04）、`switch_space` 的 2s 确认、
  全屏特判、collection behavior、层级与定时器均未改动。

### 2026-11-23 owner 修订：方向导航永不切换 Space

owner 推翻了本票原定的「跨 Space 的 focus 命令显式切过去」，原文：

> 方向导航不应该切换不同的 space，方向导航应该找不到窗口，不切换是正确的行为。
> 只有明确指定 id 才切换。

语义变更（`crates/spool-daemon/src/engine_host.rs`）：

- `activate_in_visible_space` 的 `ActivationSpaceOrigin::Command` 分支不再调用
  `switch_to_window_space_and_activate`。目标窗口不在 Visible Space 时，与指针路径一样
  **不激活**，只记一条 `activation refused across a Space boundary` 诊断并返回 `false`；
  对方向导航就是「找不到窗口」。
- 删除 `switch_to_window_space_and_activate`、`display_for_activation_space` 与
  `display_lists_space`：守卫改为永不切换后已无调用方，不留死代码。
- 显式指定目标的命令不受影响：`space switch <id|next|prev>` 走
  `switch_space_target`，`space move <space> --follow` / `display move <target> --follow`
  走既有 follow 路径，它们仍按原语义显式切换。
- `verify_window_in_confirmed_space` 保留：display focus、容器 follow 与
  `try_activate_focused_container` 仍在确认切换后用它复核实时归属。

测试变化（`crates/spool-daemon/src/engine_host/tests.rs`）：

- `focus_command_switches_to_the_target_space_before_activating` 改写为
  `directional_focus_never_switches_to_the_target_space`：目标在 Space 8、可见 Space 7 →
  `activated` 为空、`space_switch_requests` 为空、`activation_order` 为空、一条诊断。
  反向验证：把 Command 分支临时改回直接 `activate_window`，该用例变红
  （`directional navigation must not activate a window outside the Visible Space: [WindowId(2)]`）。
- 删除原 `focus_command_refuses_to_activate_when_the_space_switch_fails`：方向导航不再
  发起切换，`switch_space_outcome` 对该路径已无意义；其失败语义被「完全不调用
  switch_space」的断言覆盖。
- `focus_command_in_the_visible_space_activates_without_switching` 与
  `focus_command_refuses_activation_when_the_live_space_is_unreadable` 保持不变并通过。
- 显式 `space switch` 路径由既有 `switch_space_target_*` 测试覆盖，均通过。

执行结果：`cargo test -p spool-daemon` → 265 passed, 0 failed。

「显式指定目标」的命令清单（均未改动，仍会切换 Space）：

- `spool space switch <id|next|prev>` → `EngineHost::switch_space_target`。
- `spool space move <id|next|prev> --follow` → 容器迁移的 follow 分支
  （`desktop.switch_space` → 确认 → `verify_window_in_confirmed_space` → 激活）。
- `spool display move <left|right|up|down|display-id> --follow` → 同一 follow 分支
  （目标显示器当前 Space 是显式指定的迁移目标）。

不属于「显式目标」、因而不切换 Space 的入口：`spool focus <dir|tiling|floating|...>`、
`spool swap <dir>`、`spool toggleFloating`、方向热键，以及 `display focus`
（只在目标显示器当前显示的 Visible Space 内激活，本来就不切换）。
`EngineHost` 里 maximize enter/exit 与 `activate_restored_windows` 仍直接调用
`activate_window`（本票已登记为范围外发现），它们既不经过本守卫，也不属于方向导航。

遗留同步项（本票边界外）：`issues/05-real-machine-verification.md` 的路径 A 仍写着
「跨 Space 的焦点命令只产生一次显式切换」，已被本次修订推翻；owner 人工验收时应改为
「跨 Space 的方向导航不切换、不激活」。

已知限制（修订后仍成立）：守卫只拒绝激活与切换，不会回滚引擎已经前移的 focus target；
当引擎树与实时 Space 归属不一致时，RPC 的 `focusedWindow` 仍可能回显该目标。
正常的方向导航在可见 Space 链内解析，不存在跨 Space 目标，因此这是实时事实漂移时的兜底。
