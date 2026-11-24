# 03 — 调整比例状态

Status: ready-for-agent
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
