# 13: 建立 Rust workspace 与迁移护栏

Type: task

**需要构建：** 维护者获得可构建、可测试、受依赖方向与覆盖账本保护的 Rust workspace 骨架；Swift 基线继续运行，但最低支持版本已明确提升到 macOS 27，Rust 尚未成为默认 daemon。

Blocked by: —

Status: resolved

- [x] 建立 `spool-domain`、`spool-config`、`spool-ipc`、`spool-platform`、`spool-daemon`、`spool-cli`、`spool-testkit` 与薄 `spool` binary 的 workspace 骨架，全部 `publish = false`。
- [x] 依赖 DAG、窄 façade、Apple 类型不越过 `spool-platform` 等规则有可执行的机械检查。
- [x] `scripts/check`、`test-fast`、`test-contract`、`test-e2e`、`test-system`、`build` 的行为边界建立；缺失后续能力时给出清晰失败而不是假绿。
- [x] Coverage Ledger、schema drift 和 pre-commit 自测脚手架建立，并能验证“删除测试必须同提交记录替代”。
- [x] 最低 macOS 版本提升到 27，相关 architecture-reset 事实同步更新。
- [x] Swift 基线仍通过；Rust workspace 通过格式化、lint 与空测试；daemon variant 尚未切为默认。


## Answer

已完成 Rust workspace 与迁移护栏基础。

- 建立 8 个 Rust crate 的 workspace；所有 package `publish = false`，根 `Cargo.toml` 只作 workspace。
- `scripts/check-workspace` 按 normal/dev/build 校验完整依赖、精确 public façade allowlist、Apple/unsafe 边界（含 build script 与 C/ObjC shim）以及当前 Swift target 集合。
- Coverage Ledger 以当前 49 suites / 447 个 `@Test` 声明建立，所有 suite 暂为迁移期 `pending`。
- pre-commit 安装到共享 Git hooks；13 个真实提交测试覆盖 Swift/Rust 测试删除、同数量测试替换、suite identity rename、替代 evidence、空 evidence、文件 rename、删除账本、complete-phase evidence 与 pending。
- Rust DTO 与 Swift 使用同一组 6 个 IPC fixtures；覆盖未知 method 与双端 round-trip。Swift 生成契约进入 App-only `SpoolIPC` target 的暂时排除目录，正式接入 App 编译属于 ticket 14。
- typeshare CLI 精确要求 1.13.4，生成文件 drift check 通过。
- `scripts/check`、`test-fast`、`test-contract` 通过；`test-e2e` / `test-system` 在能力尚未实现时明确 exit 2。
- 两种 `scripts/build --daemon swift|rust` 入口通过，并把 App 与选定 `spool` 并排 stage 到独立 variant 目录；Swift daemon 仍是默认，Rust 仅为 scaffold。
- `Package.swift` 已提升到 `.macOS(.v27)`，architecture-reset spec 的 minimum-version 事实已同步。

验证：

- 开工前 `swift test`：447 tests / 49 suites。
- `./scripts/check`：通过。
- `./scripts/test-fast`：Rust workspace + Swift 447/49 通过。
- `./scripts/test-contract`：Rust fixture tests 7 条 + Swift runtime contract 通过；未知 method 在双端 round-trip。
- `./scripts/build --daemon swift` 与 `./scripts/build --daemon rust`：通过。
- `./scripts/test-e2e`、`./scripts/test-system`：按预期 exit 2，原因分别为 ticket 14 与 ticket 16 尚未实现。
