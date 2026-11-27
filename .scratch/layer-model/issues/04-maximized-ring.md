# 04 — maximized 边框进 Underlay，并给最大化窗口留一圈 ring

Status: ready-for-agent
Blocked by: 03 — Underlay 画板
Requires: macos-27, accessibility, visual-observation

Type: task

## 用户可见结果

最大化后，窗口四周留出一圈 ring（外沿），`maximized` 边框画在 ring 里，从普通窗口下方仍然可见。代价是最大化窗口比今天略小，ring 处露出桌面/backdrop；换来的是分层规则统一，`maximized` 边框不再需要「画在窗口之上」的特例。

## 要做的

1. **几何**（`crates/spool-domain`）
   - 新增纯函数 `maximize_target_rect(visible_frame, ring) -> Rect`：从 `visible_frame` 四边等量内缩；宽度/高度不足时返回最小可用矩形或明确错误，不产出负尺寸。
   - 在 `apply_maximize_layout`（`crates/spool-domain/src/layout.rs:1105`）里把目标效果从 `PlaceRealWindow(screen_bounds)`（`:1180`）改为 `PlaceRealWindow(maximize_target_rect(screen_bounds, ring))`。`screen_bounds` 仍用于 offscreen 停放、`frame_is_visible` 与返回帧记录，不要改这些语义。
   - `screen_bounds` 的来源仍是 `display.visible_frame`（`crates/spool-daemon/src/engine_host.rs:1197`）。
2. **ring 宽度（本票设计点）**
   - 候选：复用 `space_padding`（`crates/spool-domain/src/config.rs:188`，默认 6pt）；复用 `container_padding`（`:191`，默认 6pt）；新增独立配置键。
   - 默认实现复用 `space_padding`：它已经是「`visibleFrame` → Space 内区」的唯一既有 inset，不需要新配置键，也不会把 ring 混成 Container Padding 的几何（ADR-0027）。
   - 若真机观感要求不同宽度，再升级为独立配置键；选择与理由写进 `## Answer`，不静默改成第二套隐藏常量。
3. **呈现**（`crates/spool-domain::presentation` + `spool-platform`）
   - `BackdropPresentationSpec.maximized.window_level` 从 `Floating` 改为 `BelowNormal(1)`（`crates/spool-domain/src/presentation.rs:415-423`），这样 `route_backdrop_surfaces`（`crates/spool-domain/src/backdrop.rs:170-184`）会把它路由到 Underlay。
   - `maximized` 面的矩形不能再等于「已应用窗口 frame」——那会被窗口完全盖住。改为**包住窗口 + ring 的矩形**：窗口 frame 外扩 ring（或直接取 `visibleFrame`），边框宽度 1pt 画在该矩形外沿；窗口覆盖内部后，外沿仍在 ring 中可见。更新 `BackdropSurface.rect` 的注释（`crates/spool-domain/src/backdrop.rs:24`）。
   - `OverlayWindow::present_decorations`（`crates/spool-platform/src/overlay.rs:554-612`）不再绘制 `maximized`；Underlay 按 03 的 layer 计划绘制它。
4. **cover-first 与返回**
   - 目标可能是 proxy；ADR-0021 的次序不变：先呈现/保持替身，再写真实 frame；退出时先写回返回 frame，再撤替身。ring 只改目标 frame。
   - `MaximizeState.target_return_frame` 与 `parked_return_frames`（`crates/spool-domain/src/known_spaces.rs:106-115`）继续记录进入前的真实 frame，不受 ring 影响。
   - 最大化时焦点 band 与 `maximized` 边框的优先级仍按 ADR-0029（`maximized > focus`），不出现双圈。
5. **不做**
   - 不新建第二套布局树；不改 Window Chain、Slot Profile、Focus Owner、Layout Memory。
   - 不决定 #109 的动画路线；ring 不引入动画。

## 验收

- [x] `maximize_target_rect` 的表驱动测试：四边等量内缩、主屏/副屏/负 origin、极窄显示器、ring = 0、ring 大于可用尺寸。
- [x] 最大化布局的目标矩形等于 `visible_frame` 内缩 ring；停放窗口、`frame_is_visible`、返回帧记录语义不变。
- [x] `maximized` 面被路由到 Underlay（`BelowNormal(1)`），Overlay 不再出现 maximized layer；无 maximize 时没有任何 maximized layer。
- [x] 边框 layer 的矩形包住真实窗口 frame，边框外沿落在 ring 内；确定性测试断言「layer 不被窗口 frame 完全覆盖」。
- [x] 退出 maximize 恢复原 frame；目标为 proxy 时 cover-first 的调用顺序保持不变（现有 `maximize_proxy_target_reveals_writes_then_dismisses_on_the_next_frame` 仍绿；ring 只改目标 frame）。
- [x] ring 宽度来源在 `## Answer` 记录（默认 `space_padding`），没有硬编码的第二个常量。
- [x] `cargo test -p spool-domain`、`cargo test -p spool-platform`、受影响的 `spool-daemon` 测试通过。`./scripts/check` 按本轮硬约束未运行，由协调者在合入时跑全量。

## 测试范围

```shell
cargo test -p spool-domain
cargo test -p spool-platform
cargo test -p spool-daemon
./scripts/check
```

## 真机项

- [ ] 待人工验收：最大化窗口四周 ring 宽度观感可接受；边框在窗口下方仍清晰可见；不与焦点 band、容器 padding 产生双重边或宽度跳变。
- [ ] 待人工验收：最大化进入/退出时 cover-first 不露桌面；目标为 proxy 时无空白帧。
- [ ] 待人工验收：全屏 Space、菜单栏自动隐藏、Stage Manager 暂停下 ring 与边框的表现符合预期。

## 执行说明

从干净 worktree 起步；只跑相关 crate。先把 ring 的几何与路由做成确定性可测，再做真机观感；真机项保持未勾选并写 `待人工验收`，不要用截图之外的推断代替。

## Answer（实现记录）

### ring 宽度：复用 `space_padding`

- 最终取值：`config.space_padding.largest_inset()`，默认 6pt，**没有新增配置键，也没有第二个硬编码常量**。
- 为什么是 `space_padding` 而不是 `container_padding`：`space_padding` 是 `visibleFrame → Space 内区` 的既有唯一 inset；`container_padding` 是 Container Rect → 窗口的间隙（ADR-0027），把 ring 折进去会制造第二套窗格几何。ADR-0038 §6 只要求「单一来源、与 band 的 padding 关系写清楚」。
- 为什么取四边最大值：`maximize_target_rect` 按票面要求四边等量内缩，而 `LayoutPadding` 允许非对称。取 `max` 保证最大化窗口不会侵入任何一边的 padding band；默认四边 6pt 时就是 6pt。方法 `LayoutPadding::largest_inset()` 即唯一换算点。

### 几何

```text
visible_frame 1920×1080 @ (0,0), ring=6
  → window   (6, 6, 1908, 1068)        maximize_target_rect
  → border   (0, 0, 1920, 1080)        = window frame + ring = visible_frame
  → ring 厚 6pt，边框 1pt 画在 border layer 外沿

visible_frame (0,25,1000,750), ring=6
  → window   (6, 31, 988, 738)
  → border   (0, 25, 1000, 750)
```

`maximize_target_rect` 对每轴把 inset 夹到半宽/半高，ring 大于可用尺寸时返回 0×0 且 origin 居中，绝不产出负尺寸；ring ≤ 0 等价于 0（NaN 也被当作 0）。

### 层级与路由

| 项 | 迁移前 | 迁移后 |
| --- | --- | --- |
| `maximized.window_level` | `Floating` | `BelowNormal(1)` |
| `band_style(Maximized)` | `None` | `Some(border-only)` |
| `overlay_paint(Maximized)` | `Some` | `None` |
| 画板 | Floating `OverlayWindow.decorations` | Underlay `UnderlayPlan` band layer |
| layer 矩形 | 已应用窗口 frame（被窗口完全覆盖） | `visibleFrame` = 窗口 frame + ring |

`route_backdrop_surfaces` 是唯一路由点，因此 `OverlayWindow::present_decorations` 不再收到 maximized；`LevelDispatchBackdrop` 未改调用序列。无 maximize 时 `backdrop_surfaces` 不产生 maximized surface，Underlay 也没有该 layer。

### 保持不变

- 停放窗口、`frame_is_visible`、`MaximizeState.target_return_frame` 与 `parked_return_frames` 仍用未内缩的 `screen_bounds`；ring 只改目标的 `PlaceRealWindow`。
- cover-first（ADR-0021）次序未改：先 reveal / 保持替身，再写真实 frame；退出先写回返回 frame，再撤替身。现有 proxy 覆盖测试仍绿。
- 焦点 band 与 maximized 不并存：maximize 分支只返回 maximized surface，优先级按 ADR-0029 不变，无双圈。

### 验证

- `cargo test -p spool-domain`：305 passed（+1 `maximize_target_rect` 表驱动、+1 非零 ring 布局、+1 border 包住窗口、+1 `largest_inset`；原 301）。
- `cargo test -p spool-platform`：lib 205 passed（+1 maximized band layer）、probe/bin 91 passed。
- `cargo test -p spool-daemon`：533 passed（+1 ring + border-layer 可见性端到端；原 532）。
- `cargo fmt --all` 干净。
- `./scripts/check` 未运行（本轮硬约束），由协调者在合入时跑全量。

### 真机

三条真机项全部保持未勾选，转票 07 `待人工验收`；确定性测试只证明几何、路由与 layer 不被完全覆盖，不能证明观感、cover-first 无露底或全屏 Space 下的表现。
