# 01 — 配置：spacePadding + containerPadding，gap 弃用

Status: resolved
Blocked by: none
Requires: none

Type: task

## 目标

把 `LayoutConfig` 的布局间距配置从「四边 `padding` + 标量 `gap` + `backdropSpread`」
改成「四边 `spacePadding` + 标量 `containerPadding`」，并让旧字段不再生效。

## 背景

见 `.scratch/container-padding/spec.md` 与 ADR-0027。现状：

- `padding: LayoutPadding`（四边表，默认 12）：`crates/spool-domain/src/config.rs:66`
- `gap: f64`（默认 12）：`crates/spool-domain/src/config.rs:67`
- `backdrop_spread: f64`（默认 6，parser 里默认 `gap / 2`）：`config.rs:70`、`parse.rs:20`
- parser 读 `padding` / `gap` / `backdropSpread`：`crates/spool-config/src/parse.rs:15-20`
- 默认配置：`crates/spool-config/resources/default.lua:5-6`

## 修复

- `LayoutConfig`：
  - `padding: LayoutPadding` 改名为 `space_padding`，语义不变；默认四边 **6**。
  - 新增 `container_padding: f64`，默认 **6**，要求有限且 `>= 0`。
  - 删除 `gap` 与 `backdrop_spread`。
- parser：
  - 读 `spacePadding` 四边表（沿用 `read_padding` 的逐字段回退语义）。
  - 读 `containerPadding` 数值；负数 / 非有限值报配置错误。
  - 旧全局 `padding`、`gap`、`backdropSpread` 一律忽略，并各向 stderr 打一条迁移警告
    （`gap` 的警告要给出 `containerPadding = gap / 2` 的建议值）。不做静默兼容。
- `resources/default.lua`：改成 `spacePadding = { top = 6, bottom = 6, left = 6, right = 6 }`
  与 `containerPadding = 6`，删掉 `gap`。
- `spool-domain/src/lib.rs` 的导出保持 `LayoutPadding`，不导出 `gap`。
- 启动日志 `crates/spool-daemon/src/lib.rs:91` 的 `configGap` 改为
  `configContainerPadding` 与 `configSpacePadding`。

## 测试范围

```shell
cargo test -p spool-domain
cargo test -p spool-config
cargo test -p spool --test config_cli
```

覆盖：

- 省略全部字段 → `space_padding = 6/6/6/6`，`container_padding = 6`。
- `spacePadding = { top = 4 }` → 其余边回退默认。
- `containerPadding = 0` 合法；负数、`1/0`、`0/0`、字符串非法。
- 只写旧 `padding` / `gap` → 配置仍按新默认解析，且 stderr 有迁移警告。
- bundled default 的文档值断言更新。
- `config_cli.rs` / `files.rs` 里以旧字段为样例的测试改用新字段。

## 真机验收

1. `spool config check` 在旧配置上打印迁移警告但仍返回新默认值。
   `待人工验收`
2. 用新配置启动 daemon，启动日志包含 `configContainerPadding = 6`。 `待人工验收`

## Answer

已实现。`LayoutConfig` 现在是 `space_padding: LayoutPadding`（默认四边 6）与
`container_padding: f64`（默认 6），`gap` / `backdrop_spread` 已删除。parser 读
`spacePadding` 表与 `containerPadding` 数值；旧 `padding` / `gap` / `backdropSpread`
被忽略并在 stderr 各打一条迁移警告。`default.lua` 与启动日志已同步。
`cargo test -p spool-domain` 192 passed，`cargo test -p spool-config` 29 passed，
`cargo test -p spool-daemon` 269 passed，`cargo test -p spool --test config_cli` 3 passed。
真机项保持 `待人工验收`。
