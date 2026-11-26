# 01: 配置归一为规范文档，并提供 JSON 前端

Status: resolved
Blocked by: none
Requires: none

**解除条件：** spec 的 [Q12](../spec.md#开放问题待-owner-拍板)（文件发现）与 Q13（默认文件与十进制）拍板后转 `ready-for-agent`。

**用户可见结果：** 用户可以把配置写成 `config.json`，Spool 用同一套语义加载它；现有的 `init.lua` 继续工作；`spool config check` 对两种格式都给出带文件、行列与字段路径的错误；任何一处非法仍然整份回退到随包默认。

**依据：** [ADR-0036](../../../docs/adr/0036-config-normalizes-to-a-plain-data-document.md)；spec 的「规范配置文档」「归一化点」两节。

## 要做的

1. 定义规范配置文档模型：顶层字段沿用现有 camelCase 配置名，新增 `schemaVersion`（省略视为 1）与 `windowRules`（本期只要求能解析空规则列表）。值域限制为 null/bool/number/string/array/object。
2. 把现有 Lua 读取路径改成两段：先求值并组装成 `ConfigValue` 纯数据树，再交给**唯一校验器**产出 `LayoutConfig` + `KeyBinding[]`（`RuleSet` 允许为空）。现有字段的一个读取器不等于一个校验器——类型/范围/互斥规则集中在一处。
3. 新增 JSON 前端：解析成同一棵 `ConfigValue`，走同一个校验器。`schemaVersion` 未知时整份回退并报错。
4. 错误带位置：JSON 给 `file:line:col`，Lua 给 `config.lua:<line>` + 字段路径；错误信息同时给出字段路径（如 `windowRules.rules[1].match.bundleId`）。
5. 文件发现：按 spec Q12 的推荐实现单文件 + 扩展名 + 多候选优先级与诊断；`spool config path` 打印实际选中的文件，`spool config effective` 显示来源格式。
6. 未知字段策略：顶层未知字段忽略；`keys` 条目与 `windowRules` 子树内的未知字段是错误。
7. Lua 前端拒绝非纯数据：`windowRules` 内出现函数、userdata、线程、数组/对象混用、非字符串键（数组下标除外）→ 整份回退。
8. `config check` 保持只读（绝不创建/备份/改写）；`config reset/show` 语义不变。

## 验收

- [x] 同一份配置分别用 JSON 与等价 `init.lua` 写出，产出的 `LayoutConfig` 与 `KeyBinding[]` 逐字段相等。
- [x] 现有 `default.lua`（含 `1/3`、`2/3` 算术）仍加载成功，解析结果与今天一致。
- [x] 一个字段类型错误 → 整份配置回退；不是「其它字段生效、这一个用默认」。
- [x] `windowRules` 内出现函数/闭包 → 整份回退并给出 `config.lua` + 字段路径。
- [x] JSON 语法错误与字段错误都带 `file:line:col`；Lua 求值错误带 `config.lua:<line>`。
- [x] 顶层未知字段仍被忽略；`keys`/`windowRules` 内的未知字段被拒绝。
- [x] 多个候选配置文件时按 Q12 优先级选择并打印诊断；`config path` 与 `effective` 如实显示。
- [x] `config check` 在文件不存在时不以任何方式创建文件；内容逐字节不变。
- [x] `cargo test -p spool-config`、`cargo test -p spool-domain` 通过；`cargo fmt --all` 已运行。

## 测试范围

- `spool-config`：表驱动覆盖每个字段的类型/范围/默认值；JSON 与 Lua 的等价性；错误位置断言；整份回退。
- `spool-domain`：`LayoutConfig` 的默认值与范围常量不因重构漂移。
- 不测内部 `ConfigValue` 枚举的字段布局；只测加载结果与错误文本中的可观察部分。
- 现有 `spool-config` 的 `load_from_source` 回退测试是范式：写一份坏配置，断言所有字段都是默认值，而不是只断言出错字段。

## 真机项

- 无。纯确定性配置行为。

## Answer

**落地。** `spool-config` 现在是两段式：每个前端只产出 `ConfigValue` 纯数据树，唯一校验器
（`validate.rs`）产出 `LayoutConfig` + `RuleSet`；Lua（`lua.rs`）、JSON、TOML、YAML 共用同一条
路径。文件发现按 Q12 的单一顺序（`init.lua` > `config.toml` > `config.yaml` > `config.yml` >
`config.json`）在 `files.rs`，`config path` / `effective` / `check` 打印实际选中的文件与格式，
`check` 只读。

**证据。** `cargo test -p spool-config`（含 `json_toml_yaml_and_lua_documents_are_field_for_field_equal`、
`invalid_rules_fall_back_to_bundled_defaults_as_a_whole`、`a_rule_function_rejects_the_whole_document`、
`check_is_read_only_and_distinguishes_missing_and_invalid_files`、
`discovery_prefers_init_lua_and_reports_shadowed_candidates`）与 `cargo test -p spool-domain`
全绿；本票无真机项。状态在 owner 于 2026-11-26 采纳全部开放问题推荐后由 `needs-info` 更正为
`resolved`。
