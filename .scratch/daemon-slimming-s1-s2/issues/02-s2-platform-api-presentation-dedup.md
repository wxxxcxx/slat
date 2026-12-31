# 02: S2 清除 platform-api 内的 macOS 视觉/呈现规格与重复 Toast 类型

Status: resolved
Blocked by: none
Requires: none

**需要构建：** 将 `StandInPresentationSpec`、`StandInControlsPresentationSpec`、`ToastPresentationSpec`、`ToastText`、`BackdropPresentationSpec` 中属于 macOS 视觉/呈现实现的规格与常量和实现归入 `slat-platform-macos`；`slat-platform-api` 只保留跨 OS 语义 DTO（`presentation.rs` 的 `ToastText`/`ToastSpec` 为 canonical）。删除无生产调用方的 `SplitDividerHover`（含导出）与 `FloatingLayer` 逐方法转发 core `CoreFloatingLayer` 的重复层，迁移必要的 classifier/cache 归属；删除 `legacy/presentation/standin.rs` 的 Apple 风格常量（数值不变）。迁移 `slat-platform-macos` 和 `slat-daemon` 调用点；与 S3+ 的 legacy 文件按路径分工，不对 `legacy/mod.rs` 做大重排，改动最小化。保留现有替身与动画语义，不删除、不弱化。

- [x] `rg -n 'PresentationMaterial|PresentationWindowLevel|StandInPresentationSpec|ToastPresentationSpec' crates/slat-platform-api/src` → 无匹配
- [x] `cargo test -p slat-platform-api -p slat-platform-macos` → 全部 `test result: ok`
- [x] `cargo test --workspace` → 退出 0
- [x] `./scripts/check` → 退出 0
- [x] `./scripts/real-machine-regression run --suite core --json` → `FAIL: 0`，`PASS: 18`、`BLOCKED: 9`（单显示器/单 Space 限制；不得把 BLOCKED 写成 PASS）
- [x] 每票独立提交，提交信息标注 `S2`；视觉常量只搬家不改数值；不改 S3+ 范围

## Answer

### 实现提交

- S2 初始实现提交：`352c744e22ad5f0b8489d98ba1b899751347bd72`（`S2: move presentation specs to macos and remove duplicates`）
- S2 review 修复实现提交：`ebd455dd20a745d26bf42a486a2b93f523ae9049`（`S2: address review findings`）

### Review 修复内容

- 补齐测试身份与 ledger：在 `.scratch/rust-core-rewrite/test-ledger.toml` 的 `layoutconvergencetests-1` replacement 中登记全部 36 条 S2 删除/迁移的 Rust 测试身份（`旧 path::name -> 新 path::name`），并确认每个目标身份在目标路径真实存在；`./scripts/check-ledger --staged` 通过（输出 `@Test declarations: 15 -> 15`，退出 0）。
- 补回 6 条 SplitDividerHover 行为测试到 `crates/slat-daemon/src/engine_host/overlay_reveal/divider_hover_tests.rs`（复用真实 `OverlayReveal`/`RevealTiming` 状态机：0ms enter、120ms leave、重入取消、idle leave 无 transition、dragging 优先与释放、reset 清除 pending hide）；未重新引入无调用方的 `SplitDividerHover` 类型。
- 补回 `split_handle_windows_stay_out_of_the_application_window_cycle` 到 `crates/slat-platform-macos/src/overlay/tests.rs`，验证实际 Overlay 面板使用的 `overlay_collection_behavior()`：Transient=true、IgnoresCycle=true、CanJoinAllSpaces=false、FullScreenAuxiliary=false。
- 消除重复 backdrop 路由：`crates/slat-platform-api/src/legacy/backdrop/surfaces.rs` 提供单一共享路由函数 `route_backdrop_surfaces_with`，`LevelDispatchBackdrop::present` 通过谓词调用它，不再内联复制路由循环；band/overlay 结果不变。
- 消除重复 Toast 类型与转换层：macos 直接消费 canonical `slat_platform_api::ToastSpec`/`ToastText` 渲染；删除第二套 `ToastPresentationSpec`、`ToastEasing`、`ToastShadowSpec`、`ToastStrokeSpec` 与 `from_semantic` 转换；视觉常量、`card_size`/`toast_rect`/时长解析保留在 `crates/slat-platform-macos/src/presentation_specs/toast.rs` 作为 macos 函数/测试辅助，数值、缓动、时长与行为未变。

### 实际命令输出（干净工作区，HEAD = `ebd455dd20a745d26bf42a486a2b93f523ae9049`）

1. `rg -n 'PresentationMaterial|PresentationWindowLevel|StandInPresentationSpec|ToastPresentationSpec' crates/slat-platform-api/src`
   - 无匹配，退出码 1（无输出）。

2. `cargo test -p slat-platform-api -p slat-platform-macos`
   - `test result: ok. 445 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out`（slat-platform-api）
   - `test result: ok. 487 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out`（slat-platform-macos）
   - doc-test 目标均 `test result: ok. 0 passed; 0 failed`；`standin first-present band smoke test: PASS`。

3. `cargo test --workspace`
   - 退出 0；27 个 suite 全部 `test result: ok`，合计 2336 passed / 0 failed。

4. `./scripts/check`
   - 退出 0；`workspace checks passed`、`document contracts passed`、`real-machine doc contract tests passed`、`real-machine preflight tests passed (16)`、`real-machine check probe tests passed (4)`、`14 hook test(s) passed.`。

5. `./scripts/real-machine-regression run --suite core --json`（干净工作区）
   - 最终 run ID：`20270101T024415-40803`
   - 证据目录：`.build/real-machine-regression/20270101T024415-40803/`
   - manifest：`.build/real-machine-regression/20270101T024415-40803/manifest.json`
   - manifest `git.commit`：`ebd455dd20a745d26bf42a486a2b93f523ae9049`；`dirty: false`
   - 结果计数：`PASS: 18`、`FAIL: 0`、`BLOCKED: 9`，共 27 个 core case（整体 status 为 `BLOCKED`、退出码 3，因为存在预期的硬件 BLOCKED case；`FAIL` 为 0）。
   - 9 个 BLOCKED 均为单显示器/单 Space 限制：`RM-FOCUS-002`、`RM-DISPLAY-001`、`RM-DISPLAY-003`、`RM-DISPLAY-004`（缺第二显示器）；`RM-SPACE-002`、`RM-SPACE-003`、`RM-RULES-001`、`RM-RULES-004`、`RM-RULES-005`（缺第二用户 Space）；未记为 PASS。
   - 说明：前一轮干净运行 `20270101T024042-40027` 命中已知偶发 `RM-PERF-003`（合成拖动未生效，17 PASS / 1 FAIL / 9 BLOCKED），重跑后达到 `18 PASS / 0 FAIL / 9 BLOCKED` 基线。

### 保留语义

- 替身与动画相关测试覆盖全部保留，未删除或弱化替身/动画逻辑；视觉常量数值、Toast 缓动/时长/行为保持不变。
