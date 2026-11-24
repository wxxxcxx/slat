# 04 — 最大化状态

Status: resolved
Blocked by: 01
Requires: macos-27, accessibility, visual-observation

Type: task

**解除条件**：owner 确认 spec 的开放问题 5（默认色）与 6（最大化必须画在窗口之上）。
本票默认用 `accent`，并采用「窗口之上、纯边框」的画法。

## 目标

Maximize 期间，被放大的窗口获得一圈状态边框；退出 Maximize 后立即消失：

```lua
backdrop = {
  maximized = { background = "none", border = "accent" },
}
```

## 背景

- Maximize 是 Known Space 的瞬时布局模式：`crates/spool-domain/src/known_spaces.rs:78-88`，
  `crates/spool-domain/src/engine.rs:603-613`（`maximize_for_space` / `is_maximizing`）。
- 目标窗口被直接写到 `display.visible_frame`：`crates/spool-daemon/src/engine_host.rs:648-662`
  传入 `display.visible_frame`，`crates/spool-domain/src/layout.rs:879`
  生成 `PlaceRealWindow(screen_bounds)`。
- 进入：`engine_host.rs:549-646`；退出：`:671-...`；显示器变化强制退出：
  `engine_host/reconcile.rs:59,81,229-236`。
- 现有覆盖规则会把「铺满 `visible_frame`」的窗口底板隐藏
  （`engine_host.rs:55-59`、`:3100-3131`），这正是最大化状态不能沿用 band 面的原因。

## 修复

1. **几何**：面 key = `BackdropSurfaceKey::Window(target)`，矩形 = 本趟 Maximize 布局
   写入的 `display.visible_frame`，圆角 = `windowCornerRadius`。
   不读 `compute_container_layout`：最大化时容器几何不是屏幕上的实际几何。
2. **呈现**：该面用 Floating 层级、纯边框、`ignoresMouseEvents(true)`、
   transient + ignoresCycle（与 `system_interaction.rs:576-585` 的反馈窗口同构）。
   这是 `BackdropStyle` 里唯一一个 `window_level = Floating` 的状态。
3. **规则**：`maximized` 面**不**参与覆盖隐藏；一个 Space 处于 maximize 模式时，
   只输出最大化窗口这一块面（其余窗口被 park，不画任何 band 面）。
   退出 Maximize 后回到正常的候选状态集合。
4. **优先级**：低于三种拖动状态与 `splitResize`，高于 `focus`。
   进入 Maximize 会取消所有 pointer interaction（`engine_host.rs:636`），
   所以与拖动状态实际互斥。
5. **配置**：新增 `maximized` 键；`LayoutConfig` 与 `default.lua` 同步。
6. **触发点**：`execute_maximize`、`exit_maximize`、`exit_maximize_in_space`、
   `finish_maximize_lifecycle_exits`、以及所有既有 `present_focus_backdrop()` 调用点
   都走同一个 `present_backdrop()`。

## 测试范围

```shell
cargo test -p spool-domain
cargo test -p spool-config
cargo test -p spool-platform
cargo test -p spool-daemon
```

覆盖：

- 进入 Maximize：出现唯一一块 `Maximized` 面，矩形 = `visible_frame`，
  层级是 Floating，`ignoresMouseEvents = true`。
- 最大化期间不输出任何 band 面（其他窗口已 park）。
- 退出 Maximize / 被放大窗口关闭 / 显示器变化强制退出：面撤销，回到焦点面。
- 覆盖规则不影响 `Maximized` 面（即使 `is_full_screen` 为真也照画；
  原生全屏走的是另一条路径，按现状不产生该面）。
- 不产生窗口写入、Dirty Mark、reconcile；不改变 Focus Owner。

## 真机验收

1. `⌥Enter` 放大后，屏幕可用区边缘出现一圈状态边框，菜单栏与 Dock 不被遮住。 `待人工验收`
2. 再次 `⌥Enter` 退出后边框消失，窗口回到原布局，底板回到焦点状态。 `待人工验收`
3. 最大化期间切换显示器/拔插显示器触发强制退出时，边框不残留。 `待人工验收`
4. 边框不拦截点击，最大化窗口仍可正常交互。 `待人工验收`

## 边界

- 不改 Maximize 的生命周期、park/rescue 规则、返回 frame 记录。
- 不把最大化变成原生全屏，不改菜单栏/Dock 可见性。
- 不为 park 的窗口画任何面。

## Answer

已实现（w-implement）。

- `BackdropCandidates::maximized` 取 `engine.maximize_target()`；`backdrop_surfaces`
  在 maximize 模式只输出一块 `BackdropSurfaceKey::Window(target)` 面，矩形 =
  `display.visible_frame`（即 `apply_maximize_layout` 实际写入的 frame），圆角 =
  `windowCornerRadius`，样式层级 Floating、纯边框、`ignoresMouseEvents`。
- 覆盖豁免：`visible_backdrop_surfaces` 对 `Maximized` 面直接放行，即使窗口报告
  `is_full_screen` 或铺满 `visible_frame`。
- maximize 期间不输出任何 band 面；退出（再次 `⌥Enter`、目标关闭、显示器变化强制退出）
  都会重算并回到焦点面。
- 配置新增 `maximized`（默认 `background = "none"`、`border = "accent"`），
  `default.lua` 同步。该边框最终由 overlay 阶段接管同一视觉，配置形状不变。

评审（w-code-review）发现并已修复：`BackdropCandidates` 全字段已填后残留
`..default()` 触发 `clippy::needless_update`（会让 `scripts/check` 失败）；最大化目标
重复实现 `EngineState::maximize_target()`；最大化断言塞在生命周期测试里且缺退出路径
（补了「显示器变化强制退出」与「目标关闭」两条撤销断言、`is_full_screen` 覆盖豁免断言，
并把面快照抽成 `last_backdrop_surfaces`）。`Floating` 层级由
`BackdropPresentationSpec` 单元测试覆盖；`ignoresMouseEvents` 是所有底板窗口的构造属性，
由 system probe 的拖动面契约断言。新配置键的解析测试已加入 `parse.rs`。

验证：

```shell
cargo test -p spool-domain    # 200 passed
cargo test -p spool-config    # 31 passed
cargo test -p spool-platform  # 73 + 16 passed
cargo test -p spool-daemon    # 276 passed
cargo check -p spool-platform --bins
cargo clippy -p spool-domain -p spool-config -p spool-platform -p spool-daemon --all-targets
```

真机项保持 `待人工验收`。
