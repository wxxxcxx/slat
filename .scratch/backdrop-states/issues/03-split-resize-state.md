# 03 — 调整比例状态

Status: resolved
Blocked by: 01
Requires: macos-27, accessibility, input-monitoring, visual-observation

Type: task

**解除条件**：owner 回答 spec 的开放问题 5（`splitResize` 默认色）。本票默认用 `accent`。

## 目标

拖动某个 Split Handle 时，被调整的那块区域整块亮起：

```lua
backdrop = {
  splitResize = { background = "none", border = "accent" },
}
```

松手（或取消）后立即消失。

## 背景

- 手势状态：`SplitHandleDrag`（`crates/spool-domain/src/overlay.rs:210-291`），
  daemon 字段 `crates/spool-daemon/src/engine_host.rs:254`。
- 开始：`crates/spool-daemon/src/engine_host/interaction.rs:174-182`；
  每次移动：`:451-482`（`drag()` 返回 `SplitHandleDelta` 后重建 placements）；
  结束：`:519-541`；取消：`:612-621`。
- placement 已带 `parent_rect`（`crates/spool-domain/src/overlay.rs:73-80`），
  由 `compute_container_layout` 算出（`:90-137`）。
- 容器矩形密铺：子容器矩形之并恒等于父容器矩形（`crates/spool-domain/src/tree.rs:211-235`）。

## 修复

1. **几何**：面 key = `BackdropSurfaceKey::SplitResize`（单例），矩形 =
   当前 active placement 的 `parent_rect`，圆角 = `windowCornerRadius + containerPadding`。
   不逐叶画，避免内部接缝出现双线。
2. **匹配**：沿用 `is_valid_for` 的判定（split_id + left_child_index + orientation，
   `overlay.rs:277-286`）在 `current_split_handle_placements()` 里找到当前 active placement。
   找不到（边界已消失、Space 不可见）就撤销该面。
3. **优先级**：`splitResize` 高于 `focus` / `maximized`，低于三种拖动状态；
   存在时抑制其 `parent_rect` 内窗口的窗口级面（避免同圈 padding 带叠两色）。
4. **配置**：新增 `splitResize` 键；`LayoutConfig` 与 `default.lua` 同步。
5. **触发点**：`begin_pointer_interaction` 的 split 分支、`update_pointer_drag` 的
   `SplitHandleDrag` 分支、`end_pointer_interaction`、`cancel_split_handle_drag`、
   `cancel_pointer_interactions_not_visible` 都重算底板面。
6. **层级**：`BelowNormal(1)`，与 focus 一致；不接收鼠标事件。

## 测试范围

```shell
cargo test -p spool-domain
cargo test -p spool-config
cargo test -p spool-platform
cargo test -p spool-daemon
```

覆盖：

- 开始拖动：出现唯一一块 `SplitResize` 面，矩形 = 该 Split 的父容器矩形。
- 拖动过程中比例变化：面矩形随父容器矩形更新（嵌套 split 下父容器不变时为 no-op）。
- 焦点叶在该父容器内时，焦点面被抑制，只剩一块 `SplitResize` 面。
- 结束 / 取消 / 边界失效 / Space 或显示器变化：面撤销，Slot Profile 与几何结果不变。
- `containerPadding = 0` 时面矩形仍为父容器矩形，边框落在窗口接缝上。
- 不产生窗口写入、Dirty Mark、reconcile。

## 真机验收

1. 按住横向 Split Handle 拖动时，左右两个容器组成的整块区域被一圈状态边框包住。 `待人工验收`
2. 拖动纵向 Handle 时同样成立；嵌套 split 下只高亮被拖动那一层的父区域。 `待人工验收`
3. 松手后边框立即消失，比例结果与无该功能时一致。 `待人工验收`
4. 浅色与深色壁纸下边框都可见（默认 accent）。 `待人工验收`

## 边界

- 不改比例计算、最小尺寸裁剪、Slot Profile 持久化与 handle 命中几何。
- 不改把手药丸的材质、尺寸与光标。
- 不给每个子容器单独画边框。

## Answer

已实现（w-implement）。

- `SplitHandleDrag::current_placement(&placements)` 取代散落的身份元组比较，
  `is_valid_for` 复用它；`present_backdrop` 直接用已绑定的 `tree` 与
  `display.visible_frame` 求 `parent_rect`，不再额外读一次 display inventory。
- 拖动开始时出现唯一一块 `BackdropSurfaceKey::SplitResize` 面，矩形 =
  被拖动 Split 的父容器矩形，圆角 = `windowCornerRadius + containerPadding`；
  其 `parent_rect` 内的窗口级面被抑制。开始、移动、松手、取消、Space/显示器失效
  都会重算。
- 优先级：`splitResize` 高于 `maximized`（pure function 里显式先判 split），
  低于三种拖动状态。
- 配置新增 `splitResize`，默认 `background = "accent"`（语义背景固定 12% alpha）+
  `border = "accent"`；`default.lua` 同步。

评审（w-code-review）发现并已修复：maximized 的提前返回会让它压过 splitResize
（改为 split 优先）；`present_backdrop` 为取 `parent_rect` 又读了一次 displays
（改用已绑定的 tree/display），并把这处匹配收敛到 `current_placement`；
`SplitHandleDrag::active()` 暴露冻结几何易误用（改私有）；松手路径只经
`apply_interactive_layout` 间接刷新，显示器/tiling 关闭时会残留 resize 面
（`split_handle_drag.end()` 后直接 `present_backdrop()`）；README 的默认值与
`default.lua` 不一致（已同步）。补充了「split 胜过 maximized」与「Space 失效取消
并清除 resize 面」的确定性测试。

评审期间 owner 追加 scope 调整：拖动三态的轮廓归 Floating overlay，backdrop 只保留背景色。
本票一并落地（三态 border/width 归零、文档写明归属、测试 host 显式开启拖动底色），
详见 02 票 Comments。

验证：

```shell
cargo test -p spool-domain    # 200 passed
cargo test -p spool-config    # 31 passed
cargo test -p spool-platform  # 73 + 16 passed
cargo test -p spool-daemon    # 276 passed
cargo clippy -p spool-domain -p spool-config -p spool-platform -p spool-daemon --all-targets
```

真机项保持 `待人工验收`。
