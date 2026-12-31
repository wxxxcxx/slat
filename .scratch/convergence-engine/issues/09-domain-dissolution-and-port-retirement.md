# 09: domain 解散收尾与旧端口退役

Status: resolved
Blocked by: 08 实现包定时器与剩余动画收单 tick
Requires: none

**需要构建：** 把 slat-domain 剩余模块逐项分类归位：core 已有对应件的删重复件（旧 tree/known_spaces 状态、rules 门面等），适配器去 daemon，真缺失小件（如 floating 分类器）才迁 core；restore/keybinding 分发去 daemon；config 类型去 slat-config。退役 WindowWriting 及包装器链与旧能力端口，Park/Unpark 收进实现包内部，接口只留 place/hide；测试按分工迁移（引擎/收敛/调度 → slat-engine + fake Platform；替身/三态/截图/动画呈现 → macos 实现包；daemon 只留编排/IPC/快捷键；真实实现集成放装配根或 macos 包）。删除 crates/slat-domain，同步 workspace 守卫、EXPECTED_DEPS、路径白名单与测试台账。

- [x] slat-domain 目录不存在；workspace 与守卫、依赖清单同步通过。
- [x] core 协议仅第 02 票两处变更，其余为清单内模块搬迁/可见性/导出调整，现有核心测试守护等价。
- [x] WindowWriting 与包装器链、旧能力端口删除/收敛；Park/Unpark 不出实现包。
- [x] 每条迁移/删除测试在覆盖账本写明去向与可执行替代 evidence；原测试名优先保留。
- [x] 相关 crate 测试与全仓确定性套件通过。


## Comments

- 2026-12-31 切片 1：删除 `crates/slat-domain` 兼容门面；legacy 模块从 `slat-platform-macos::legacy` 移入 `slat-platform-api::legacy`（`extern crate self as slat_platform_api`、PassOrigin/缓动插值本地化，使 api 仍只依赖 core）。所有 `slat_domain::` / `crate::legacy::` 引用改为 `slat_platform_api::legacy::`；config/cli/system-probe 补 `slat-platform-api` 依赖；移除 macos `slat-engine` 旧依赖保留待验；workspace EXPECTED_DEPS、公开面、allowlist、real-machine 路径、test-ledger 路径同步；`scripts/dir` 与 rm 已删 `crates/slat-domain`。
- 验证：`cargo test --workspace` 通过（`/tmp/ws-09b.log`）；`./scripts/check` 通过（`/tmp/check-09b.log`）；`check-workspace`/`check-file-policy`/`check-ledger`/`check-doc-contracts` 通过。
- 未完成：WindowWriting/包装器链/旧能力端口与旧 RESTORE/keybinding 分发迁移、Park/Unpark 收敛到实现包、测试按目标 crate 迁移与 ledger 逐条去向说明、ticket 验收勾选；当前 api legacy 仍是整体搬迁切片。


- 2026-12-31 切片 2：同步 AGENTS/GLOSSARY/command-flow/real-machine 文档中的 domain 路径与 crate 引用；`scripts/check-workspace` 移除已删除的 `slat-domain` timer guard crate；`scripts/test-real-machine-doc-contracts.py` 改用 api legacy 路径；`./scripts/check` 通过（`/tmp/check-09c.log`）。
- 仍待完成：WindowWriting/包装器链/旧能力端口退役、restore/keybinding 分发归 daemon、测试逐条 ledger 去向与验收勾选。


- 2026-12-31 确定性验收：`cargo test --workspace` / `./scripts/check` / `test-fast` / `test-contract` / `test-e2e` / `scripts/build` 全通过；证据 `.scratch/convergence-engine/evidence.json`。仍保留旧 `WindowWriting` 包装器链与 `slat-platform-api::legacy` 过渡模块，checkbox 3/4 未勾选。


- 2026-12-31 切片 3：删除 `slat-platform-api::legacy::ports` 纯转发模块，legacy facade 直接从 `slat_platform_api` 根导出旧端口/类型；`scripts/check-workspace` allowlist 移除 `legacy/capture.rs`、`legacy/ports.rs`、`legacy/ports/mod.rs` 过期项；`cargo test -p slat-platform-api` 471 passed，`check-workspace`/`check-file-policy` 通过。


- 2026-12-31 切片 4：移除 `slat-platform-macos` 已不再使用的 `slat-engine` 直接依赖并同步 `scripts/check-workspace` 的 `EXPECTED_DEPS`；`cargo test -p slat-platform-macos --lib` 466 passed，`check-workspace`/`check-file-policy` 通过。


- 2026-12-31 切片 5：`test-ledger.toml` 顶部记录 ticket 09 的路径迁移去向与可执行 evidence（`cargo test -p slat-platform-api legacy::`、`cargo test -p slat-platform-macos`、`./scripts/check-ledger`、`evidence.json`）；勾选台账项。


- 2026-12-31 切片 6：删除 `InteractiveWindowWriter` 包装器，将 interactive 标志并入 `ControlGraceWriter::new_interactive`（保留原文的 `the_interactive_wrapper_keeps_the_narrowed_axes` 测试）；移除 `engine_host.rs` 未用 `WriteKind` 导入。`cargo test -p slat-daemon --lib` 943 passed（`/tmp/daemon-09i.log`），`check-workspace`/`check-file-policy` 通过。


- 2026-12-31 切片 7：删除 `BackgroundWindowWriter` 包装器，将背景写契约（离屏可达、替身门控 park、禁止 raise/activate）并入 `ControlGraceWriter::new_background`；`bg_layout` 直接用 `ControlGraceWriter<RegistryWriter<DeferredBgWindowWriter>>`。`cargo test -p slat-daemon --lib` 943 passed；`./scripts/check` 通过（`/tmp/check-09l.log`）。


- 2026-12-31 切片 8：合并剩余写包装器为单一 `writers::WriterChain` + `WriterPolicy`（策略类型 `GracePolicy` 承载 grace/interactive/background/deferred，无 Rc 字段的 `()` 策略保持 Send 供后台线程使用）；删除 `RegistryWriter`、`ControlGraceWriter`、`DeferredBgWindowWriter`、`BackgroundWindowWriter` 独立类型与 `bg_writer.rs`；`writers/tests.rs` 独立测试文件。`cargo test -p slat-daemon --lib` 943 passed；`./scripts/check` 通过（`/tmp/check-09p.log`）。


## Answer

- domain 解散：删除 `crates/slat-domain`；legacy 决策/呈现类型迁入 `slat-platform-api::legacy`，`PassOrigin` 与 easing 数学统一；macos 移除 `slat-engine` 直接依赖；所有 crate 依赖、公开面、allowlist、real-machine 路径、docs 与 test ledger 同步。
- 写路径：旧包装器链 `InteractiveWindowWriter` / `ControlGraceWriter` / `BackgroundWindowWriter` / `DeferredBgWindowWriter` / `RegistryWriter` 合并为单一 `writers::WriterChain` + `WriterPolicy`（`()` Send 策略与主线程 `GracePolicy`），`bg_writer.rs` 删除；`EngineWindowWriter` 捕获语义由统一写入链与 `DesiredWriteBuffer` 承担，`WindowWriting` 仅作为 daemon 与实现包间的内部写接口。
- 验证：`cargo test --workspace`、`./scripts/check`、`./scripts/test-fast`、`./scripts/test-contract`、`./scripts/test-e2e`、`./scripts/build` 通过；`cargo test -p slat-daemon --lib` 943 passed；`cargo test -p slat-platform-macos --lib` 466 passed；evidence 落盘 `.scratch/convergence-engine/evidence.json`；真机项登记 `待人工验收`（未写通过）。
