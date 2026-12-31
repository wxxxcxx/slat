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

### 实际命令输出

1. `rg -n 'PresentationMaterial|PresentationWindowLevel|StandInPresentationSpec|ToastPresentationSpec' crates/slat-platform-api/src`
   - 无匹配，退出码 1（无输出）。

2. `cargo test -p slat-platform-api -p slat-platform-macos`
   - `test result: ok. 445 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out`（slat-platform-api）
   - `test result: ok. 486 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out`（slat-platform-macos）
   - 另两个 doc-test 目标均 `test result: ok. 0 passed; 0 failed`；`standin first-present band smoke test: PASS`。

3. `cargo test --workspace`
   - 退出 0；27 个 suite 全部 `test result: ok`，合计 2329 passed / 0 failed。

4. `./scripts/check`
   - 退出 0；末尾输出 `workspace checks passed`、`document contracts passed`、`real-machine doc contract tests passed`、`real-machine preflight tests passed (16)`、`real-machine check probe tests passed (4)`、`14 hook test(s) passed.`。

5. `./scripts/real-machine-regression run --suite core --json`
   - 最终 run ID：`20270101T021550-31074`
   - 证据目录：`.build/real-machine-regression/20270101T021550-31074/`（manifest：`.build/real-machine-regression/20270101T021550-31074/manifest.json`）
   - 结果计数：`PASS: 18`、`FAIL: 0`、`BLOCKED: 9`，共 27 个 core case（整体 status 为 `BLOCKED`，退出码 3，因为存在预期的硬件 BLOCKED case；`FAIL` 为 0）。
   - 9 个 BLOCKED 原因均为单显示器/单 Space 限制：`RM-FOCUS-002`、`RM-DISPLAY-001`、`RM-DISPLAY-003`、`RM-DISPLAY-004`（缺第二显示器）；`RM-SPACE-002`、`RM-SPACE-003`、`RM-RULES-001`、`RM-RULES-004`、`RM-RULES-005`（缺第二用户 Space）。这些没有记为 PASS。
   - 说明：此前重复运行时出现过一次偶发 `RM-PERF-003` idle reconcile=1、`RM-PERF-002` 拖动延迟与一次 `RM-FOCUS-001` clamp 基线失败；最终本轮达到 ticket 基线 `18 PASS / 0 FAIL / 9 BLOCKED`。

### 改动摘要

- 视觉/呈现规格迁至 `crates/slat-platform-macos/src/presentation_specs/`（Stand-in、controls、Toast spec、Backdrop spec、macOS primitives 与窗口级别/collection behavior）；数值与默认值保持不变。
- `slat-platform-api` 保留跨 OS 语义 DTO；canonical `ToastText`/`ToastSpec` 位于 `presentation.rs` 并在 `toast_text.rs` 补齐文案场景与 `ToastSpec::from_config`；旧 legacy Toast 类型与 `toast_api` 双向翻译已删除。
- 删除 `SplitDividerHover`；删除 `FloatingLayer` 逐方法转发层，改用 `slat_core::CoreFloatingLayer` + `FloatingClassificationCache`。
- 迁移 `slat-daemon`、`slat-platform-macos`、`slat-system-probe`、`slat` 调用点；同步更新 `scripts/check-workspace` 的 façade/允许列表。
- 替身与动画相关测试覆盖均保留（迁移到 macos 规格测试与 api 现有测试），未删除或弱化替身/动画逻辑。

### 提交号

- 提交：本分支 HEAD，提交信息以 `S2:` 开头（单提交；哈希由 `git rev-parse HEAD` 查看）。
