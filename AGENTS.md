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

每张 ticket 开工前与提交前各跑一次 `swift test`；worktree 之间共享同一套配置，`swift test --package-path .` 即可。测试数量基线：`.scratch/architecture-reset/spec.md` 的硬约束由 `.git/hooks/pre-commit` 机械执行——它会拒绝任何让测试数量下降的提交。提交被它拦下时不要用 `--no-verify` 绕过，除非在提交信息里说明为什么那条测试确实该消失。

## Build

`swift build` 与 `swift test` 都在仓库根目录执行。不要用 `swift build -c release` 验证改动，它比 debug 慢一个数量级且不增加证据。当前最低支持版本记录在 `Package.swift` 的 `platforms` 里；改动它必须同时更新 `.scratch/architecture-reset/spec.md` 中记录的事实。
