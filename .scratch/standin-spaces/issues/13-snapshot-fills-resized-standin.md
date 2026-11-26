# 13 — 替身窗口尺寸变化时快照立即铺满

Status: resolved
Blocked by: —

Requires: none

Type: task

## 目标

替身窗口的当前快照在窗口尺寸变化后立即按 `ScaleAxesIndependently` 拉伸到完整可见区域，不依赖下一次截图到达；圆角与遮罩在任意尺寸下保持正确。

## 已核实的事实

- 替身窗口本身是非 resizable 的 borderless `NSWindow`；尺寸变化入口是 `SystemStandInPresenter::present()`，布局目标变化时会再次经过 `prepare_effect()` 调用 `present()`。
- `present()` 当前会设置 window frame、`effect_view`、`snapshot_view` 与 `icon_view` 的 frame，因此单次 present 后各 frame 一致。
- `effect_view` 是 window contentView，AppKit 会随窗口 size 调整它；其 layer 已有 `masksToBounds = true` 与 presentation corner radius。
- `snapshot_view` 与 `icon_view` 没有 autoresizing mask。若 contentView/window 在两次 present 之间改变尺寸，子视图不会随父 bounds 更新，旧快照只会在下一次截图触发 present 后贴合。

## 期望与范围

- `snapshot_view` 与 `icon_view` 使用 width + height sizable autoresizing，跟随 `effect_view` bounds。
- 快照继续使用 `NSImageScaling::ScaleAxesIndependently`，任意 aspect ratio 变化都铺满窗口。
- 圆角继续由 `effect_view.layer.masksToBounds` 与 `cornerRadius` 保证，不引入第二套视觉常量。
- 增加确定性几何测试，覆盖 autoresizing mask、present 使用的 snapshot/icon frame，以及尺寸变化后 layer 的遮罩配置；真实 AppKit 跟随效果保留在真机视觉验收。
- 真机视觉验证本轮明确标记为待执行，不宣称 PASS。

## 验收

- [x] `snapshot_view` 和 `icon_view` 注册 width + height sizable autoresizing mask。
- [x] 确定性测试覆盖 autoresizing mask，以及不同 content bounds 下快照 frame 等于 bounds、图标保持居中。
- [x] 测试覆盖共享 layer 配置中的 `masksToBounds` 与 corner radius，并确认设置 layer frame 后仍保持。
- [x] `cargo test --workspace`、`swift test --package-path .`、`./scripts/check`、`./scripts/test-fast` 全部通过。
- [x] Ticket 的 Answer 写明实现、测试结果与真机视觉验收待执行状态。

## Answer

**已修复替身的尺寸变化跟随路径；确定性验证通过，真机视觉验收待执行。**

根因核实：替身窗口的尺寸只能经 `present()` 改动，布局目标变化时也会重新 present；但 `snapshot_view` 与 `icon_view` 没有 autoresizing mask。窗口/contentView 若在两次截图之间调整尺寸，子视图 frame 会停留在旧 bounds，直到下一次截图再次 present。

实现：

- 两个子视图均设置 `NSViewWidthSizable | NSViewHeightSizable` autoresizing mask；`effect_view` 显式启用 `autoresizesSubviews`，其作为 contentView 继续由 AppKit 随窗口缩放。
- `present()` 改为读取 `effect_view.bounds()` 后再写子视图 frame，快照 frame 始终取实际 content bounds；图片缩放仍为 `ScaleAxesIndependently`。
- `masksToBounds` 与 `cornerRadius` 统一经 `configure_effect_layer()` 设置；新增测试确认共享配置设置 layer frame 后仍保持遮罩与 10pt 圆角。
- 新增两条确定性测试：宽度/高度 sizable mask 精确匹配；content bounds 从 `320×180` 变到 `800×200` 时快照 frame 始终等于 bounds、图标保持居中。真实 AppKit 自动跟随仍由待执行的真机视觉验收确认。

验证结果：

```shell
cargo test --workspace                  # PASS
swift test --package-path .             # PASS，15 tests / 3 suites
./scripts/check                         # PASS
./scripts/test-fast                     # PASS
```

**真机视觉验收待执行：** 本轮未运行 `test-system` 或 real-machine suite，也未在真实桌面改变替身尺寸；不能将本票视为真机视觉 PASS。仍需按下方“真机视觉验收（待执行）”逐项确认即时拉伸与圆角效果。

## 真机视觉验收（待执行）

- [ ] 在真实 macOS 桌面让一个窗口进入替身态，改变其布局容器尺寸。
- [ ] 不等待新截图，确认旧快照立即拉伸铺满新尺寸，宽高比变化时不出现留边。
- [ ] 确认四个圆角与内容遮罩在拉伸后仍正确。
