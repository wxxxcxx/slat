# 05 — 文档、术语与测试账本同步

Status: resolved
Blocked by: 03, 04
Requires: none

Type: task

## 目标

把 `gap` 时代的用户文档与领域文档同步到 `spacePadding` / `containerPadding` 模型，
并在实现完成后更新测试账本与真机 evidence 指针。

## 背景

本分支已经落下：

- `.scratch/container-padding/spec.md`
- `docs/adr/0027-container-padding-owns-the-gap.md`
- `GLOSSARY.md`：新增 `Container Padding` / `Space Padding` / `Container Rect` /
  `Usable Rect`，`Gap` 标为弃用，改写 Focus Backdrop、Split Handle、Split Handle Bounds
- `README.md`：配置示例与迁移说明

## 修复

- 检查 README 与 `docs/` 中仍把 `gap` 当现行概念的句子，改成新术语。
- `.scratch/layout-core/spec.md` 是历史文档：在 §2 配置表与 `gap` 相关段落加一行
  「已由 ADR-0027 / `.scratch/container-padding/spec.md` 取代」，不重写历史结论。
- 代码注释里把 `gap` 当现行几何的说法改掉（如
  `crates/spool-platform/src/system_interaction.rs:174` 的「split-handle gap」）。
- 实现里改名或删除测试后，更新 `.scratch/rust-core-rewrite/test-ledger.toml`：
  同一提交内写明可执行替代 evidence；不得只删不补。
- 若 `docs/agents/real-machine-regression.md` 受影响，登记本 feature 的
  `待人工验收` case。

## 测试范围

```shell
cargo test -p spool-domain
cargo test -p spool-config
swift test --package-path . --filter SpoolAppCoreTests
```

文档改动本身不跑全量；以 `./scripts/check-doc-contracts`（若存在）或提交前 review 为准。

## 真机验收

1. README 的迁移步骤能在一份旧 `padding` + `gap` 配置上得到预期新配置。 `待人工验收`
2. 术语表与 ADR 不再把 Gap 描述为现行几何输入。 `待人工验收`

## Answer

已落。README 配置示例与迁移说明、GLOSSARY 的 `Container Padding` / `Space Padding` /
`Container Rect` / `Usable Rect` / 弃用 `Gap`、ADR-0027 与 `.scratch/container-padding/spec.md`
均已同步；`docs/adr/0002` 仍成立，历史 `.scratch/layout-core/spec.md` 由 ADR-0027 指向。
`.scratch/rust-core-rewrite/test-ledger.toml` 无需改动：本轮只新增/改写 Rust 单元测试，
没有删除、合并或改名既有 suite 覆盖。真机项保持 `待人工验收`。
