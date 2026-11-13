# Agent Instructions: Spool

本文档为参与 Spool 项目的 AI Agent 提供开发规范与指引。

## Agent skills

### Issue tracker

本仓库的 issue 与 spec 以 Markdown 文件存放在 `.scratch/` 下（本地 Markdown tracker）。See `docs/agents/issue-tracker.md`.

### Triage labels

五个规范分诊角色与 `Status:` 字符串同名：`needs-triage`、`needs-info`、`ready-for-agent`、`ready-for-human`、`wontfix`。See `docs/agents/triage-labels.md`.

### Domain docs

单上下文（single-context）布局：仓库根目录 `GLOSSARY.md` 加 `docs/adr/`。See `docs/agents/domain.md`.

## Verification

每张 ticket 开工前与提交前各跑一次 `swift test`；worktree 之间共享同一套配置，`swift test --package-path .` 即可。

测试治理以 `.scratch/test-surface-deepening/spec.md` 的迁移账本为准。提交钩子的源码是 `.githooks/pre-commit`，用 `scripts/install-pre-commit.sh` 安装到共享 Git 目录；它只统计 `Tests/**/*.swift` 中的 `@Test` 声明，不再把旧式 `func test...` 名称重复计数。提交钩子的行为测试是 `scripts/test-pre-commit.sh`。

测试声明数允许下降，但必须是有替代的下降：同一提交必须更新 `.scratch/test-surface-deepening/spec.md` 的迁移账本，写明旧测试、替代接口测试、删除理由以及覆盖是否保留。账本未随提交更新时，钩子拒绝该提交；规则不再是“测试数量只能上升”。被规则拦下时修测试或补账本，永远不要用 `--no-verify` 绕过。

2026-11-13 review 修正后的冻结基线是 **250 个 `@Test` / 44 个 suite**；这是逐契约审计后的观测值，不是 KPI。测试文件按模块目录组织在 `Tests/SpoolOSTests/` 下（`Coordinator`、`Tree`、`Layout`、`Floating`、`Settings`、`LuaConfig`、`System`、`IPC`、`UI`、`App`、`TestSupport`），新增或移动测试时保持该边界与 SwiftPM 自动发现。

## Build

`swift build` 与 `swift test` 都在仓库根目录执行。不要用 `swift build -c release` 验证改动，它比 debug 慢一个数量级且不增加证据。当前最低支持版本记录在 `Package.swift` 的 `platforms` 里；改动它必须同时更新 `.scratch/architecture-reset/spec.md` 中记录的事实。
