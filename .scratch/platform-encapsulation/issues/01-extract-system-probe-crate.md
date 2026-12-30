# 01: 将真机系统探针拆出为独立工具 crate

Status: resolved
Blocked by: none
Requires: none

**需要构建：** 将真机系统探针工具从产品平台 crate 移出为独立的 workspace 工具 crate，使产品代码量口径和产品构建产物彻底与诊断/探针工具解耦；同时保留探针作为独立的真机验证入口，原有探针构建、清理与回归脚本照常工作。

- [x] 真机系统探针迁出产品平台 crate，成为独立 workspace 工具 crate（`publish = false`），产品平台 crate 不再包含任何探针二进制或源码。
- [x] 产品构建（`./scripts/build`）不编译也不依赖探针工具 crate。
- [x] 探针工具仍可独立构建运行，现有探针构建、路径发现、清理与真机回归脚本全部适配新 crate 并保持兼容。
- [x] 同步更新 workspace 边界守卫（依赖白名单与公开文件白名单），`./scripts/check` 全绿。
- [x] 现有确定性测试（受影响 crate、脚本自测及 `./scripts/test-fast`）全部通过，无行为变化。

## Answer

- 新建独立 workspace 工具 crate `crates/slat-system-probe`（`publish = false`），将原 `crates/slat-platform/src/bin/slat-system-probe.rs` 与 `slat_system_probe/` 整体迁入，并移除 `slat-platform` 中不再使用的 `serde`/`serde_json` 依赖。
- 适配 `scripts/build-system-probe`、`scripts/real-machine-regression` 路径映射、`scripts/check-workspace`（`EXPECTED_DEPS`、`EXPECTED_PUBLIC_FACADE`、Apple/unsafe 隔离与 `SYSTEM_PROBE_BINARIES`）及 `.scratch/rust-core-rewrite/test-ledger.toml`（登记 96 个迁移单测与 `cargo test -p slat-system-probe` 证据）。
- 验证：`cargo test -p slat-system-probe`（96 passed）、`cargo test -p slat-platform --lib`（375 passed）、`./scripts/build-system-probe`、`./scripts/build`（`cargo tree -p slat` 不含 `slat-system-probe`）、`./scripts/check` 与 `./scripts/test-fast` 全部通过。
