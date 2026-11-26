# 02: TOML 与 YAML 前端共用同一校验器

Status: resolved
Blocked by: 01（配置归一为规范文档，并提供 JSON 前端）
Requires: none

**解除条件：** 票 01 落地后转 `ready-for-agent`。

**用户可见结果：** 用户可以把同一份配置写成 `config.toml` 或 `config.yaml`，加载结果、默认值、回退行为与错误语义和 JSON/Lua 完全一致；`spool config check` 对每种格式都给出精确定位。

**依据：** [ADR-0036](../../../docs/adr/0036-config-normalizes-to-a-plain-data-document.md)；spec 的「等价 TOML」「等价 YAML」「归一化点」三节。

## 要做的

1. 新增 TOML 与 YAML 前端，只负责解析成规范配置文档的 `ConfigValue`；不得新增第二套校验或第二种回退语义。
2. 依赖进工作区统一 pin；评估并记录维护成本（YAML 解析器的类型歧义、锚点/别名、重复键；TOML 的日期类型需要拒绝或显式转换）。
3. 错误带 `file:line:col`；YAML 的重复键、未知标签、非字符串 mapping key 都按配置错误处理。
4. 修正文件发现：`config.toml` / `config.yaml` / `config.yml` / `config.json` 与 `init.lua` 的优先级按 Q12 的裁决；`config path` / `effective` / `check` 覆盖所有格式。
5. 文档与 `config show`：给出与 `default.lua` 等价的 TOML/YAML 片段，并让 `spool config show --format toml|yaml|json` 把随包默认渲染成对应格式；**不新增第二份运行时默认**。

## 验收

- [x] 同一份文档用 JSON、TOML、YAML、Lua 四种写法加载，产出的 `LayoutConfig` + `RuleSet` 逐字段相等。
- [x] 每种格式的语法错误与字段错误都带 `file:line:col` 与字段路径。
- [x] YAML 的重复键、锚点/别名展开、数字/布尔歧义按文档化行为处理，不静默改变类型。
- [x] TOML 的日期/时间类型被明确拒绝（配置 schema 没有日期类型）。
- [x] 未知 `schemaVersion`、未知规则字段、非法正则在所有格式下都整份回退。
- [x] `config check` 对每种格式都只读；`config path` 显示实际选中的文件与格式。
- [x] 新增依赖版本在工作区 pin，`cargo deny`/供应链检查（若仓库有）无新增高/中风险。
- [x] `cargo test -p spool-config` 通过；`cargo fmt --all` 已运行。

## 测试范围

- `spool-config`：跨格式 parity 表驱动；同一份语义用四种格式各写一遍，断言解析结果相等。
- 错误定位：每种格式至少覆盖语法错误、类型错误、未知字段、非法正则四类。
- 不测解析库内部；只测 Spool 的错误文本与加载结果。

## 真机项

- 无。纯确定性配置行为。

## Answer

**落地。** TOML（`toml.rs`）与 YAML（`yaml.rs`）只做 `ConfigValue` 解析，校验、默认值与整份回退
全部复用 `validate.rs`；错误由共享的 `ConfigError` 带 `file:line:col` 与字段路径。文件发现与
`config show --format`（`render.rs`）覆盖四种格式，仍只有 `default.lua` 一份运行时默认。

**证据。** `parse.rs` 的四格式 parity（`json_toml_yaml_and_lua_produce_the_same_config_value_tree`、
`json_toml_yaml_and_lua_documents_are_field_for_field_equal`）、`toml_errors_carry_line_column_and_field_path`、
`yaml_errors_carry_line_column_and_field_path`；`files.rs` 的
`discovery_prefers_toml_over_yaml_and_json`、`check_reads_toml_and_yaml_and_reports_type_errors_with_positions`、
`invalid_toml_and_yaml_fall_back_to_the_whole_bundled_default`。`cargo test -p spool-config` 全绿；
本票无真机项。状态在 2026-11-26 owner 裁决后更正为 `resolved`。
