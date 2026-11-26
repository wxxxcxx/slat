# 用户配置归一为纯数据文档，Lua 只是可执行前端

> Status: Proposed. 2026-11-26.
> 修订：ADR-0005（用户配置是一段 Lua 脚本）。规格：`.scratch/window-rules/spec.md`。
> **后续修订：[ADR-0037（移除 Lua 配置前端）](0037-remove-the-lua-config-front-end.md)**——owner 于 2026-11-27 决定只保留 JSON/TOML/YAML；本文保留当时的四前端推理作为历史记录，Lua 相关的「仍受支持」表述以 ADR-0037 为准，当前口径见 [ADR-0037](0037-remove-the-lua-config-front-end.md) 与 [drop-lua-config spec](../../.scratch/drop-lua-config/spec.md)。

ADR-0005 把配置定成 Lua 脚本，理由是「纯声明式 JSON 装不下快捷键动作表，也装不下任何条件逻辑」。事后看，这个理由只证明了**作者前端**需要注释、算值与复用，没有证明**运行时契约**必须是 Lua。运行时实际读到的已经是一棵纯数据：`keys` 是 `{ chord, action, … }` 的列表，padding/backdrop 都是表。窗口规则进一步要求配置可移植、可静态校验、能被非 Lua 工具生成；如果规则只能写成 Lua 函数或闭包，这些性质就不成立。

## 决策

配置的契约是一份**规范配置文档（Canonical Config Document）**：一个只含 `null`/`bool`/`number`/`string`/`array`/`object` 的纯数据结构，顶层字段沿用现有 camelCase 配置名，新增 `schemaVersion` 与 `windowRules`。JSON、TOML、YAML、Lua 都是它的**前端**：

1. 每种前端只负责把文件解析成同一棵 `ConfigValue` 树。
2. 只有**一个校验器**做 schema、类型、范围与规则语义校验，产出 `LayoutConfig` + `RuleSet`。
3. 错误必须带位置：规范格式给 `file:line:col`，Lua 给 `config.lua:<line>` + 字段路径。
4. Lua 可以保留算术、表构造与注释作为作者糖，但 `windowRules` 子树求值后必须是纯数据；函数、闭包、userdata、线程一律拒绝。
5. ADR-0005 的沙箱、双预算、整份回退与 `config` 子命令语义不变；`default.lua` 仍是唯一的随包默认。

## 考虑过的方案

- **保持 Lua-only**：否决。owner 的硬约束是「不管用户用什么格式写，最后都归一到同一个 schema」；Lua-only 排除了 JSON/TOML/YAML 用户与工具链，也让规则无法被静态校验。
- **改成 JSON-only**：否决。丢掉注释、算值与现有 `default.lua`；ADR-0005 已经证明 JSON 作为唯一作者前端不够好。前端多样性与运行时光滑契约不冲突。
- **允许规则里写函数/闭包/条件表达式**：否决。不可序列化、不可移植、不可静态校验，也无法被 `spool rules list` / `config check` 如实展示；这正是 owner 明确排除的「只有脚本语言才能表达的语法」。
- **把默认迁成 TOML/JSON，再由它生成 Lua**：暂不采纳。会动随包默认与 `config` 子命令的既有语义；先让四种前端共用校验器，默认迁移可另开票。
- **每个格式一个校验器**：否决。两套校验必然漂移；ADR-0005 已经因「两份文件 = 两套校验与两种回退语义」否过类似形态。

## 后果

- `spool-config` 需要新增 TOML/YAML 解析依赖（JSON 已有 `serde_json`），规则正则需要 `regex`；依赖版本进工作区统一 pin。
- Lua 后置校验拿不到表项行号，只能给 `config.lua` + 字段路径；规范格式能给出精确行列。这是选择多前端的已知代价，写进 `config check` 的帮助文本。
- 多个候选配置文件（`init.lua`、`config.toml`、`config.yaml`、`config.json`）需要一个确定的发现规则与诊断，否则用户不知道哪份生效；见规格 Q12 的推荐。
- 现有配置里的 `ratioPresets = { 1/3, 2/3 }` 在规范格式里要写成十进制；Lua 文件不需要改。迁移不是强制的。
- 规则的纯数据形状使 `spool rules list`、`config check`、未来的 JSON Schema 与编辑器补全都成为可能。
- 「配置只在启动时读一次」不变；热重载是独立票，归一化设计让未来可以整体替换不可变快照。
- 本 ADR 与 ADR-0005 不是替换关系：Lua 仍是受支持的作者前端与默认文件格式；被修订的是「什么才是运行时契约」。
