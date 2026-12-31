# 02: S2 清除 platform-api 内的 macOS 视觉/呈现规格与重复 Toast 类型

Status: ready-for-agent
Blocked by: none
Requires: none

**需要构建：** 将 `StandInPresentationSpec`、`StandInControlsPresentationSpec`、`ToastPresentationSpec`、`ToastText`、`BackdropPresentationSpec` 中属于 macOS 视觉/呈现实现的规格与常量和实现归入 `slat-platform-macos`；`slat-platform-api` 只保留跨 OS 语义 DTO（`presentation.rs` 的 `ToastText`/`ToastSpec` 为 canonical）。删除无生产调用方的 `SplitDividerHover`（含导出）与 `FloatingLayer` 逐方法转发 core `CoreFloatingLayer` 的重复层，迁移必要的 classifier/cache 归属；删除 `legacy/presentation/standin.rs` 的 Apple 风格常量（数值不变）。迁移 `slat-platform-macos` 和 `slat-daemon` 调用点；与 S3+ 的 legacy 文件按路径分工，不对 `legacy/mod.rs` 做大重排，改动最小化。保留现有替身与动画语义，不删除、不弱化。

- [ ] `rg -n 'PresentationMaterial|PresentationWindowLevel|StandInPresentationSpec|ToastPresentationSpec' crates/slat-platform-api/src` → 无匹配
- [ ] `cargo test -p slat-platform-api -p slat-platform-macos` → 全部 `test result: ok`
- [ ] `cargo test --workspace` → 退出 0
- [ ] `./scripts/check` → 退出 0
- [ ] `./scripts/real-machine-regression run --suite core --json` → `FAIL: 0`，`PASS: 18`、`BLOCKED: 9`（单显示器/单 Space 限制；不得把 BLOCKED 写成 PASS）
- [ ] 每票独立提交，提交信息标注 `S2`；视觉常量只搬家不改数值；不改 S3+ 范围

## Answer

（实现完成后填写实际命令输出、真机结果与提交号）
