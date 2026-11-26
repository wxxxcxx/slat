# Agent Instructions: Spool

本文档为参与 Spool 项目的 AI Agent 提供开发规范与指引。`CLAUDE.md` 被 `.gitignore` 忽略、不随仓库分发；本地需要时创建一行 `@AGENTS.md` 即可让 Claude Code 读到本文件。

## Architecture

Rust 是唯一的非 App production 实现：`spool` 同时是 daemon 与 CLI 入口，窗口引擎、Local IPC server、纯数据配置（JSON/TOML/YAML）、Apple platform adapters、全局热键、对账和恢复全部位于 `crates/`。

产品视觉与策略（替身、焦点气泡、拖拽光圈、分割把手的材质、层级、颜色、尺寸与 collection behavior）定义在 `spool-domain::presentation`；`spool-platform` 只把显式 `PresentationSpec` 映射成 AppKit 原语，不得重新硬编码视觉常量。诊断按 `com.spool` subsystem 的 `engine` / `desktop` / `capture` / `ipc` / `diagnostics` / `standin-space` category 分层。

Swift Package 只允许四个 target：`SpoolApp`、`SpoolAppCore`、`SpoolIPCClient`、`SpoolAppCoreTests`。App 只能通过 Local IPC 驱动 Rust daemon；`SpoolIPCClient` 只保留 typeshare DTO、`RPCValue`、socket helper 与 client。不要恢复 Swift daemon、CLI、server、业务引擎、旧业务 DTO、Swift/Rust backend selector 或运行时 fallback。

App 退出时只能对本 App 拉起的 daemon 发送带 30 秒 timeout 的 `.quit` RPC；发现的外部 daemon 必须继续运行。禁止用 `Process.terminate()`/SIGTERM 代替 Local IPC 停止 App-owned daemon。

`scripts/check-workspace` 是这套边界的机械 guard：Cargo DAG、`publish = false`、Apple token/`unsafe` 隔离、Swift target/product/source-root 集合与已删除目录都会检查。改动边界时必须在同一提交同步 guard。

`spool-testkit` 提供共享 fake ports、scripted desktop 与 parity harness，只允许作为 dev-dependency。`spool-status` 同时暴露 `version` 与 `schema = spool-rpc-v1`，CLI `spool status` 合并显示显示器、Space、权限与窗口事实。

## Agent skills

### Issue tracker

本仓库的 issue 与 spec 以 Markdown 文件存放在 `.scratch/` 下（本地 Markdown tracker）。See `docs/agents/issue-tracker.md`.

### Triage labels

五个规范分诊角色与 `Status:` 字符串同名：`needs-triage`、`needs-info`、`ready-for-agent`、`ready-for-human`、`wontfix`。See `docs/agents/triage-labels.md`.

### Domain docs

单上下文（single-context）布局：仓库根目录 `GLOSSARY.md` 加 `docs/adr/`。See `docs/agents/domain.md`.

### Command flow

修改快捷键、RPC 命令、swap/move 语义、pointer interaction 或 interactive layout 前，读 `docs/agents/command-flow.md`。

### Commit workflow

提交 runtime 代码或修改 real-machine evidence 前，读 `docs/agents/commit-workflow.md`。

### Feature slices

实现跨 crate 或多层能力的 feature 前，读 `docs/agents/feature-slices.md`。Ticket 必须是用户可见的纵向切片；`Requires:` 指定的 environment profile 不可用时保持 blocked，不得把 deterministic tests 写成真机通过。连续 review 发现新的跨模块问题类时，停止打补丁并重新切片。

## Verification

迭代中只运行与改动直接相关的 crate / 模块测试，目标是秒级到十几秒反馈。例如：

```shell
cargo test -p spool-domain
cargo test -p spool-platform
swift test --package-path . --filter <相关测试>
```

跨模块改动同时运行受影响的 package 及其直接下游测试。提交前，在最终代码树上运行一次完整确定性套件（不含真机测试）：

```shell
cargo test --workspace
swift test --package-path .
./scripts/check
./scripts/test-fast
./scripts/test-contract
./scripts/test-e2e
./scripts/build
```

`test-e2e` 覆盖 Rust-only 真实 UDS/CLI 与 staged Swift App 菜单、自动启停和 3 秒超时；`test-system` 覆盖 fake 无法证明的 AX/CG/SkyLight/AppKit/ScreenCaptureKit 真机行为。

真机测试（`./scripts/test-system`、`./scripts/real-machine-regression`）只在用户显式要求时运行。Ticket 中的真机项标记为 `待人工验收` 并保持未勾选，不得写成通过；未运行的真实系统行为不能由 deterministic tests 替代。

修改 `spool-platform`、display/Space、窗口写入、输入/焦点、capture/stand-in、restore/lifecycle 或 `spool-domain::presentation` 后，读取 `docs/agents/real-machine-regression.md` 确认受影响 case，并将必需的真机项登记为 `待人工验收`。用户显式要求执行时，`desktop-disruptive` case 默认允许执行，`human-required` case 必须走 prepare/verify 并附证据。
修改桌面测试入口或 evidence 契约后，读取 `docs/agents/desktop-testing.md`；所有 desktop-disruptive 入口必须通过共享测试锁串行执行。
性能回归、输入延迟或持续 Dirty Mark 问题，先读 `docs/agents/performance-profiling.md`；必须同时记录 Spool profile、daemon CPU 和停止 daemon 后的 WindowServer 基线。

覆盖变化由 `.scratch/rust-core-rewrite/test-ledger.toml` 记录。当前账本 `phase = "complete"`，49 个 suite 全部 terminal；删除、合并或改名测试时，必须在同一提交更新账本并写明可执行替代 evidence。Swift 与 Rust 测试数量只作诊断，不是质量 KPI。pre-commit 由 `./scripts/install-pre-commit.sh` 安装；不要使用 `--no-verify` 绕过。

## Engineering rules

1. 探针与测试的配置走临时目录或显式传入路径，不依赖 `~/.config/spool/profiles.json`、`config.toml`。配置永不自动创建，依赖真实用户目录的测试在干净机器上必红（`RM-INPUT-001`）。
2. 单窗断言读 WindowServer bounds 与 live facts，不等共享快照发布。读不到记 `UNVERIFIED`（exit 2），不假 FAIL 也不静默通过；共享快照会因通知风暴整代丢弃（`warming`），拿它当单窗事实来源必然抖动。
3. 提交前 `cargo fmt --all`；票内提交只跑相关 crate，可用 `--no-verify`。本条收窄 `## Verification` 的提交门禁：全量（workspace / swift / `./scripts/check`）只在 spec 收尾提交时跑一次——护栏在合并点跑一次就够，票内全量既慢又贵。
4. 合并前 agent 自己 `git rebase main` 并重跑相关 crate 测试，把 rebase 结果与测试计数写进汇报；合入 main 由编排者做——冲突由写代码的人解决最便宜。
5. 失败必须可见：任何 `return` 掉未完成工作的路径要么重试、要么计入失败计数、要么给明确诊断；不静默跳过，也不把“没做到”报成成功。反例：`graceful_restore` 枚举失败时 `return 0`，quit 于是打印干净退出。

## 门禁与证据

`./scripts/check` 只跑结构性护栏（workspace 边界、测试台账、IPC schema、文档契约、runner 契约），**不运行 cargo / swift 测试**；它绿灯不代表测试通过。测试门禁是 `cargo test --workspace` 与 `swift test --package-path .`，在 spec 收尾的提交上跑一次；票内跑受影响的 crate（见 `## Engineering rules`）。

票的完成度以 `.scratch/<feature>/` 同目录的 `evidence-NN.json`（及 `evidence.json`）为准；`Status:` 是给人和分诊看的注记，可能与现实不同步。

## 真机

启动产品用 `.build/product/spool run`（后台运行，日志重定向到 `/tmp`），不要启动 `SpoolApp`。

桌面是独占资源：同一时刻只有一个 agent 做真机，其余只跑确定性测试。`./scripts/real-machine-regression run` 起跑前会 preflight——外部 daemon 占用 socket 时整轮 `BLOCKED`（exit 3）并落盘证据；Space 切换只由探针 case 级完成，runner 只记录不切换。只改少数模块时先 `run --dry-run --changed <base>` 看会选中哪些 case。细节见 `docs/agents/real-machine-regression.md`。

已知偶发（重跑即过，不要追）：`RM-WRITE-001`（`AXWindows` 超时）、`RM-PERF-003`（合成拖动未生效）、`RM-RECON-001`（manual reconcile 不收敛）。缺第二台显示器时 `RM-FOCUS-002`、`RM-DISPLAY-001/003/004` 记为 `BLOCKED`，属预期。

## Build

`swift build`、`swift test`、`cargo build --workspace` 与 `cargo test --workspace` 都在仓库根目录执行。完整产品构建使用 `./scripts/build`，它只构建 Swift `SpoolApp` 与 Rust `spool`，并把最终一对外置于 `.build/product/`。`./scripts/test` 聚合 `test-fast`、`test-contract` 与 `test-e2e`；完整提交前验证以 Verification 节列出的不带真机的命令为准，真机系统 probes 使用 `./scripts/test-system`。

不要用 `swift build -c release` 验证改动，它比 debug 慢一个数量级且不增加证据。当前最低支持版本是 macOS 27，记录在 `Package.swift` 的 `platforms` 里；改动它必须同时更新 `.scratch/architecture-reset/spec.md` 中记录的事实。
