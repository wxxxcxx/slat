# 07b: 删除 domain 呈现模块与 containment 三态

Status: claimed
Blocked by: 07a2c Snapshot worker 与 runtime 迁入实现包
Requires: none

**需要构建：** 在 live 路径已切到 Engine + Platform/Presentation 后，物理删除 domain 的 presentation / native_anim / standin / standin_controls / backdrop / overlay / layout_presentation / capture 模块与 `layout/containment.rs` / `WindowTileState` 三态判定；三态载体选择只留在 `slat-platform-macos` 内部，core/Engine 不出现三态枚举与词汇；剩余测试迁入实现包/engine 并更新 ledger、公开面与守卫。

- [ ] domain 呈现模块与 `layout/containment.rs` / `WindowTileState` 不存在；core 无三态枚举/词汇。
- [ ] 实现包持有全部三态载体选择、替身/控件/截图/呈现语义；Engine 只剩 place(phase)/hide/show 与 observe_frames。
- [ ] 相关测试迁移并记入 test ledger；workspace 依赖/公开面/守卫同步通过。
- [ ] 行为与改造前一致，相关测试与 workspace 测试通过。


## Comments

- 2026-12-31 启动 07b 切片：`Capture`/`CaptureFailure` 从 `slat-domain/src/capture.rs` 上提到 `slat-platform-api/src/capture.rs`（与 `RgbaPixels`/`WindowScreenshot` 同处），domain `capture` 模块删除并临时 re-export api 类型；workspace 公开面同步。
- 验证：`cargo test --workspace`（`/tmp/ws-07b-capture.log`）、`check-workspace`、`check-file-policy`、`check-ledger` 通过。
- 未完成：presentation/native_anim/standin/standin_controls/backdrop/overlay/layout_presentation/capture(剩余) 与 `layout/containment.rs`/`WindowTileState` 的物理删除与 daemon/live layout 路径切换仍需继续。


- 2026-12-31 第二切片：`standin_controls` 纯几何/布局（`standin_control_band`、`standin_control_cluster`、`standin_control_plateau_size`、`StandInControlClusterLayout`）从 domain 移入 `slat-platform-macos/src/standin_controls/{layout,geometry}.rs`，其单测迁为 `layout_tests.rs`；domain `standin_controls` 目录删除，daemon 测试支持改从 macos 导入，macos 宿主与 layers 改用本地模块。domain 仅临时从 `slat-platform-api` re-export `StandInControl*` 语义类型（供未迁 presentation/standin 使用）。
- 验证：`cargo test --workspace`（`/tmp/ws-07b-controls.log`）、`check-workspace`、`check-file-policy`、`check-ledger`、`check-doc-contracts` 通过。
- 未完成：domain `presentation` / `native_anim` / `standin` / `backdrop` / `overlay` / `layout_presentation` 与 `layout/containment.rs`、`WindowTileState` 仍在；live layout 三态载体选择尚未切到 macos。
