# Stand-In Visual Distinction: Remove Gaussian Blur & Add Resident Chrome

## 1. 背景与目标

`spool` 现有的替身窗口（Snapshot Proxy）通过 CPU 三遍可分离 box blur（高斯近似）对整张截图做模糊来区分替身与真实窗口，带来两个问题：截图文字变糊影响可读性，且后台线程承担额外 CPU 模糊开销。

本次变更：
1. **彻底移除整张截图的高斯模糊流水线与配置**（`snapshot_blur` 高斯核、`BlurredRgba`、`blur_radius_points`、`standinControls.blur` 半径配置）。
2. **保留红绿灯 hover 遮罩带**（`band` + `veil` 仅用于 hover/focus 显现可交互红绿灯时遮住截图自带红绿灯，改由 `standinControls.enabled` 控制，不再绑定模糊开关）。
3. **落地新常驻替身区分视觉（方案 1）**：**清晰原图 + 轻压暗遮罩 + 细虚线内框 + 右上角极简小胶囊**，全 GPU `CALayer` 渲染、零 CPU 模糊开销。

## 2. 边界与约束

- **仅作用于 `StandInMode::Resident`**：`StandInMode::Transition`（过渡动画飞行态）保持 100% 清晰原图、无压暗/无虚线框/无胶囊，避免动画闪烁。
- **与淡出自然联动**：新增视觉元素全部作为 `effect_view` 的子视图/子图层（位于 `snapshot_view` 之上、`band_view` 与 `controls_view` 之下），`dismiss_with_fade` 动画整窗 `alphaValue` 时所有元素同步平滑淡出。
- **视觉 Token 归属领域层（ADR-0031）**：颜色、透明度、线宽、虚线间隔、内边距、胶囊尺寸与最小显示阈值均定义在 `spool-domain::presentation::standin`，平台层不硬编码魔法值。
- **向后兼容旧配置**：旧用户配置若仍含 `standinControls.blur`，按既有未知配置键策略降级为警告并照常加载（不阻断启动）。

## 3. 视觉规格（方案 1，Token 定义于 `spool-domain`）

| 元素 | 层级 | 规格 |
|---|---|---|
| **截图层** | `snapshot_view` | 始终使用清晰原图（`decoded_rgba`），不再生成或缓存模糊位图 |
| **轻压暗遮罩（Dim Veil）** | `resident_chrome_view` 底层 | 铺满替身区域，`rgba(18, 20, 24, 0.16)`（清晰可读、略柔和于真窗） |
| **细虚线内框（Dashed Border）** | `CAShapeLayer` | 沿替身圆角矩形内缩 `1.5pt`，圆角 `(corner_radius - 1.5).max(0)`，线宽 `1.5pt`，虚线 `[6.0, 4.0]`，颜色 `rgba(255, 255, 255, 0.55)`；与外置彩色实线焦点环形成鲜明区分 |
| **右上角极简小胶囊（Badge Pill）** | `resident_chrome_view` 顶层 | 距右上角内缩 `8pt`（避开左上角红绿灯），深色半透明胶囊底板 `rgba(24, 26, 30, 0.72)` + `0.5pt` 细白描边 `rgba(255, 255, 255, 0.25)` + 简洁标签 `Preview`（清晰浅灰白字 `rgba(255, 255, 255, 0.88)`）；当替身尺寸小于最小阈值（`width < 120pt` 或 `height < 60pt`）时自动隐藏胶囊，仅保留压暗与虚线框 |

## 4. 红绿灯与常驻视觉顶边锚定修复（同步修复高度变化错位）

既有红绿灯与遮罩带在替身高度变化时（如 `set_stand_in_frame`、`animate_stand_in_frame` 补间动画、`end_stand_in_frame_timeline`、或 timeline 早退 `present`）会停留在旧高度的 bottom-left `y` 坐标，导致窗口变高后红绿灯掉到窗口中间。本次一并彻底修复：
- `StandInControlLayers::set_standin_size` 同步重排 `container`、`band`/`veil` **以及**红绿灯按钮位置（不再等下一次 `present_controls`）；
- 在 `present`、`set_stand_in_frame`、`animate_stand_in_frame`、`end_stand_in_frame_timeline` 与 `set_mode(Resident)` 全部尺寸/状态同步点统一更新 `controls` 与 `resident_chrome_view` 布局，并对顶边固定元素（红绿灯/遮罩带/右上角胶囊）配置顶部锚定（`kCALayerMinYMargin` / top-left 锚定），保证补间动画期间与落地后始终紧贴左上角/右上角。

## 5. 清理范围

- 移除 `crates/spool-platform/src/snapshot_blur/kernel.rs` 及整图模糊逻辑（保留 `image.rs` 中 PNG 解码与 sharp `RgbaPixels` 转换所需的最小公共工具，或重命名为语义化图像解码模块）。
- 移除 `spool-domain` 中 `BlurredRgba`、`STANDIN_BLUR_RADIUS_DEFAULT`、`STANDIN_BLUR_RADIUS_MAX`、`CaptureRequest.blur_radius_points`、`WindowScreenshot.blur_radius`/`blurred_rgba`、`StandInControlsConfig.blur`/`blur_radius`、`StandInControlsPresentationSpec.blur`/`blur_radius`。
- 移除 `spool-daemon` 中 `capture_blur_radius_points` 透传链路。
- 更新 `crates/spool-config/resources/default.toml`（`standinControls = { enabled = true }`）与校验逻辑（旧 `blur` 键走未知键警告）。
- 更新 `docs/adr/0031-standin-controls-live-inside-the-standin-window.md` 备注与 `docs/agents/real-machine-regression.md` / `scripts/real-machine-regression` 真机验收项（标 `待人工验收`）。

## 5. 验证策略

- **确定性测试**：验证 `StandInChromePresentationSpec` 默认 token 与小尺寸胶囊隐藏计算；验证平台层 `Resident` 模式显示 `resident_chrome_view`、`Transition` 模式隐藏；验证截图采集/缓存不再产生模糊像素；验证 `default.toml` 及旧配置含 `standinControls.blur` 仅告警不报错；全量 7 条确定性门禁通过。
- **真机验收项**：登记 `RM-STANDIN-VISUAL-001`（标 `待人工验收`）：常驻替身清晰可读 + 轻压暗 + 虚线框 + 右上角胶囊；过渡动画无多余元素；淡出同步平滑；小槽位胶囊自动隐藏；hover 左上角红绿灯遮罩带仍正常。
