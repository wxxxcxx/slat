# Agent Instructions: Spool

本文档为参与 Spool 项目的 AI Agent 提供开发规范与指引。

## Agent skills

### Issue tracker

本仓库的 issue 与 spec 以 Markdown 文件存放在 `.scratch/` 下（本地 Markdown tracker）。See `docs/agents/issue-tracker.md`.

### Triage labels

五个规范分诊角色与 `Status:` 字符串同名：`needs-triage`、`needs-info`、`ready-for-agent`、`ready-for-human`、`wontfix`。See `docs/agents/triage-labels.md`.

### Domain docs

单上下文（single-context）布局：仓库根目录 `GLOSSARY.md` 加 `docs/adr/`。See `docs/agents/domain.md`.

### Rust migration

实现 App 以外的 Rust 迁移时，先读 `.scratch/rust-core-rewrite/spec.md`、当前 ticket 与 Coverage Ledger。按 ticket 的阻塞边推进；不得把未实现的测试层级当成功。

## Verification

每张 ticket 开工前与提交前各跑一次 `swift test --package-path .`。提交前还必须运行 `./scripts/check`，以及当前 ticket 涉及的测试层级：`test-fast`、`test-contract`、`test-e2e`、`test-system`。若某个层级明确返回 exit 2 表示尚未实现，记录该证据边界，不得改写成通过。

覆盖变化由 `.scratch/rust-core-rewrite/test-ledger.toml` 记录：删除、合并或改名测试时，必须在同一提交更新账本并写明替代 evidence。Swift 与 Rust 测试数量只作诊断，不是质量 KPI。pre-commit 由 `./scripts/install-pre-commit.sh` 安装；不要使用 `--no-verify` 绕过。

## Build

`swift build`、`swift test`、`cargo build --workspace` 与 `cargo test --workspace` 都在仓库根目录执行。完整产品构建使用 `./scripts/build --daemon swift|rust`，完整确定性验证使用 `./scripts/test`，真机系统 probes 使用 `./scripts/test-system`。

不要用 `swift build -c release` 验证改动，它比 debug 慢一个数量级且不增加证据。当前最低支持版本是 macOS 27，记录在 `Package.swift` 的 `platforms` 里；改动它必须同时更新 `.scratch/architecture-reset/spec.md` 中记录的事实。
