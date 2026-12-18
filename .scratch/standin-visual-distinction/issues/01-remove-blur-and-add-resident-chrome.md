Status: ready-for-agent
Blocked by: none
Requires: standin-visual-distinction
Evidence: .scratch/standin-visual-distinction/evidence-01.json

# 01 - Remove Stand-In Gaussian Blur & Implement Resident Chrome (Scheme 1)

## 目标

按 `.scratch/standin-visual-distinction/spec.md` 彻底移除替身窗口整图高斯模糊流水线与配置项，并落地「清晰原图 + 轻压暗 + 细虚线框 + 右上角小胶囊」常驻替身视觉区分方案，完成全量确定性门禁验证。

## 范围

1. **移除整图高斯模糊**：
   - 清理 `spool-domain` 中 `BlurredRgba`、`blur_radius` 相关配置/请求/截图字段。
   - 清理 `spool-daemon` 中 `capture_blur_radius_points` 透传。
   - 清理 `spool-platform` 中整图高斯模糊核与模糊缓存路径（保留 sharp RGBA 解码与 `standin_controls/band.rs` 的红绿灯遮罩带，改由 `spec.enabled` 控制）。
   - 更新 `default.toml` 为 `standinControls = { enabled = true }`，确保旧配置含 `blur` 键仅产生未知键警告且照常加载。
2. **新增常驻替身视觉区分（方案 1）并修复高度变化红绿灯错位**：
   - `spool-domain::presentation::standin` 新增常驻替身 chrome 视觉 token（轻压暗、虚线框、右上角 `Preview` 胶囊及小尺寸隐藏阈值）与纯几何布局/可见性计算函数。
   - `spool-platform::system_standin` 在 `effect_view` 内新增 `resident_chrome_view`（位于 `snapshot_view` 之上、`band_view`/`controls_view` 之下），渲染轻压暗层、`CAShapeLayer` 细虚线内框、右上角胶囊；在 `StandInMode::Transition` 自动隐藏、在 `StandInMode::Resident` 显示、在 `dismiss_with_fade` 时随整窗 `alphaValue` 同步淡出。
   - 修复红绿灯高度变化错位：`StandInControlLayers::set_standin_size` 同步重排按钮 frame；在 `present`、`set_stand_in_frame`、`animate_stand_in_frame`、`end_stand_in_frame_timeline`、`set_mode(Resident)` 全部路径同步 `controls` 与 `resident_chrome_view` 尺寸，并为顶边元素设顶部锚定确保动画期间与落地后始终固定在左上角/右上角（附回归单测）。
3. **测试、文档与全量门禁**：
   - 更新/替换既有模糊单测（同步更新 `.scratch/rust-core-rewrite/test-ledger.toml` 若涉及删改测试！），新增 chrome token/布局/Transition 隐藏/旧 `blur` 键降级警告单测。
   - 更新文档并在 `docs/agents/real-machine-regression.md` 与 `scripts/real-machine-regression` 双向登记 `RM-STANDIN-VISUAL-001`（`待人工验收`）。
   - 落盘 `.scratch/standin-visual-distinction/evidence-01.json`。
   - 跑通全部 7 条确定性门禁命令。

## 验收标准

- [ ] 整图高斯模糊代码与配置彻底移除；旧配置含 `standinControls.blur` 降级警告不报错；红绿灯 hover 遮罩带在 `enabled = true` 时仍正常。
- [ ] `Resident` 替身渲染清晰原图 + 轻压暗 + 细虚线内框 + 右上角 `Preview` 胶囊（小尺寸自动隐藏）；`Transition` 态完全隐藏；淡出同步。
- [ ] 全量 7 条确定性验证命令全绿：`cargo test --workspace`、`swift test --package-path .`、`./scripts/check`、`./scripts/test-fast`、`./scripts/test-contract`、`./scripts/test-e2e`、`./scripts/build`。
- [ ] 真机验收项（待人工验收）：`RM-STANDIN-VISUAL-001` 双向登记完成。
