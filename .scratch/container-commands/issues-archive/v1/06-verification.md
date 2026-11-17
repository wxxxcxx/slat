# 06: 契约、E2E 与真机验证

**需要构建：** 完整 deterministic、contract、staged App、真实 UDS/CLI 与 macOS 真机证据。

Status: resolved

- [x] 开工前与提交前 `swift test --package-path .`。
- [x] `cargo test --workspace`、`./scripts/check`、`test-fast`、`test-contract`、`test-e2e`、`test-system`、`build`。
- [x] `./scripts/real-machine-regression run --suite core --json`；多显示器/profile 缺失记 BLOCKED。
- [x] 覆盖 ledger 无未解释删除或改名。
- [x] ticket Answer 记录实际命令、结果与未覆盖边界。

## Answer

- `swift test --package-path .`: PASS。
- `cargo test --workspace`: PASS。
- `./scripts/check`, `test-fast`, `test-contract`, `test-e2e`, `test-system`: PASS。
- `./scripts/real-machine-regression run --suite core --json`: BLOCKED，run `20261117T182554-55859`；core 包含 `RM-SPACE-001/002` 与 `RM-DISPLAY-001/003`，其中 `RM-SPACE-001` PASS，其余三项因环境 profile 缺失或 bridge no-op 为 BLOCKED。
- `RM-SPACE-002`: BLOCKED，bridge 在当前 macOS 27 环境没有产生 membership 变化。
- `RM-DISPLAY-001`、`RM-DISPLAY-003`: BLOCKED，本机无第二块显示器。
- 未删除、合并或改名 Rust suite，因此 coverage ledger 无需变化。
