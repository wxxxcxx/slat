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

- [ ] `maximize_target_rect` 的表驱动测试：四边等量内缩、主屏/副屏/负 origin、极窄显示器、ring = 0、ring 大于可用尺寸。
- [ ] 最大化布局的目标矩形等于 `visible_frame` 内缩 ring；停放窗口、`frame_is_visible`、返回帧记录语义不变。
- [ ] `maximized` 面被路由到 Underlay（`BelowNormal(1)`），Overlay 不再出现 maximized layer；无 maximize 时没有任何 maximized layer。
- [ ] 边框 layer 的矩形包住真实窗口 frame，边框外沿落在 ring 内；确定性测试断言「layer 不被窗口 frame 完全覆盖」。
- [ ] 退出 maximize 恢复原 frame；目标为 proxy 时 cover-first 的调用顺序保持不变。
- [ ] ring 宽度来源在 `## Answer` 记录（默认 `space_padding`），没有硬编码的第二个常量。
- [ ] `cargo test -p spool-domain`、`cargo test -p spool-platform`、受影响的 `spool-daemon` 测试与 `./scripts/check` 通过。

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
