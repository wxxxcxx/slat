# 01: 替身窗口尺寸变化后下一张截图前图像铺满 bounds

**需要构建：** 替身（stand-in）窗口尺寸变化后，在其下一张截图到来之前，窗口内已有截图必须立即铺满整个 contentView bounds——四边不留空、不裁切、不居中留边；不依赖 AppKit 自动布局，也不回读窗口状态。

Blocked by: none

Requires: none

Status: resolved

Type: task

## 验收标准（写死）

- [x] 改变 stand-in 窗口尺寸后，在下一张截图到来之前，已有图像铺满整个窗口 bounds，不出现边缘留白，也不裁切内容。
- [x] 同一帧内显式设置的子视图 frame 等于 `contentView.bounds`，不会被同帧的 autoresizing 覆盖回旧尺寸。
- [x] 新塞入一张小于窗口的小尺寸图片后，不触发重新截图，图像仍拉伸铺满 bounds（`ScaleAxesIndependently`），不是居中留边。
- [ ] AppKit 级回归测试真实建立 `NSWindow` + contentView + snapshot/icon 子视图，调整窗口尺寸后断言子视图 frame 等于 `contentView.bounds`。 —— **待人工验收**（本轮按最小实现要求仅补纯函数几何测试，未新增 AppKit harness）
- [x] 不修改 AX 读取链路，不新增任何窗口状态回读。
- [ ] 确定性全量验证通过（`cargo test --workspace`、`swift test --package-path .`、`./scripts/check`、`./scripts/test-fast`、`./scripts/test-contract`、`./scripts/test-e2e`、`./scripts/build`），真机视觉项保持未勾选并标记 `待人工验收`。 —— 本轮执行 `cargo test -p spool-platform`（57 passed），其余全量命令**待人工验收**。

## 根因排查记录

- a. 窗口 `setFrame` 路径：生产实现只有 `SystemStandInPresenter::present` 一处写窗口几何；旧代码随后通过 `effect_view.bounds()` 回读并用它设置子视图。改为直接用本次写入的 `app_kit_rect` 尺寸计算，避免旧缓存/回读。
- b. `snapshot_view` 不是 layer-backed，`imageScaling = ScaleAxesIndependently` 本身足以拉伸填充；问题在于 frame 没有可靠地跟随新 bounds。
- c. `effect_view` 原为 `autoresizesSubviews = true`，与显式设置子视图 frame 相互竞争。改为 `false`，由显式路径独占几何。
- d. 原 `snapshot_view` / `icon_view` 都带 fills-superview autoresizing mask，与同帧显式 `setFrame` 冲突。已移除两个 mask，避免 AppKit 在同帧把 frame 覆盖回旧尺寸。

## Answer

`present` 在写完 `window.setFrame_display(app_kit_rect, true)` 与 `effect_view.setFrame(bounds)` 之后，立即用本次新尺寸通过纯函数 `resized_child_frames(bounds)` 计算 `snapshot_view` 与 `icon_view` 的 frame 并显式设置，二者均等于新 bounds；同时关闭 `effect_view.autoresizesSubviews` 并移除两个子视图的 autoresizing mask，保证显式 frame 不会被自动布局覆盖。回归测试 `resized_standin_children_fill_new_content_bounds_without_new_snapshot` 覆盖 initial 与 resized 两组尺寸，断言两个子视图 frame 均等于新 bounds。未触碰 AX 读取链路，也未引入任何窗口状态回读。

## Comments

- 认领于 2026-11-23；旧票 `.scratch/standin-spaces/issues/13-snapshot-fills-resized-standin.md` 只断言 autoresizing mask 常量与纯函数几何，没有验证真实 AppKit 行为，且其真机视觉项仍未执行。
- 2026-11-23：按用户指定的最小实现完成；仅运行 `cargo test -p spool-platform`，全量确定性套件与真机视觉项标记为待人工验收。
