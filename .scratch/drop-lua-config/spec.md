# 去掉 Lua 配置前端：配置收敛为 JSON / TOML / YAML

> **Status:** `ready-for-agent`
> **Owner 决定:** 2026-11-27 —— 配置不再用 Lua 脚本，只保留 JSON / YAML / TOML；迁移改为「求值 + 渲染」的一次性过渡命令，不做 AST 翻译。
> **来源:** [ADR-0037](../../docs/adr/0037-remove-the-lua-config-front-end.md)（本决定）；其设计前身是 [ADR-0036](../../docs/adr/0036-config-normalizes-to-a-plain-data-document.md)（纯数据文档归一）。
> **前置阅读:** ADR-0005（Lua 配置，历史）、ADR-0036、`GLOSSARY.md` 的「配置 / 前端 / 规范配置文档」、`docs/agents/issue-tracker.md`、`AGENTS.md` 的 Engineering rules。
> **逐行盘点:** [inventory.md](./inventory.md)（559 行 / 96 文件 + `test-e2e.py` 28 行）。
> **开放问题:** [open-questions.md](./open-questions.md)（推荐答案为本 spec 的决策默认值，owner 可覆盖）。

## 问题陈述

一个想改 Spool 配置的用户今天面对四种文件格式，其中一种（`init.lua`）需要理解 Lua 脚本求值、沙箱与双预算；随包默认也是 Lua 脚本，里面的 `1/3`、`2/3` 是脚本算术而非数据字面量。Owner 决定收敛：配置就是纯数据，前端只留 JSON / TOML / YAML 三种，Lua 求值器与 vendored Lua 依赖一并移除。

这不是假想用户：owner 自己的 `~/.config/spool/init.lua` 是 **2748 字节的真实自定义配置**，旁边还有多个 `.bak` 历史版本。硬断会直接让 owner 自己的配置失效。因此交付顺序必须先给一条能保住值的迁移路径，再删 Lua；迁移不能要求用户手写转换器或丢掉已有键位。

## 解决方案

保留已有「规范配置文档（Canonical Config Document）」管线作为唯一配置管线：**三种纯数据前端 → 同一棵 `ConfigValue` → 唯一校验器 → `LayoutConfig` + `RuleSet`**。

分两步走：

1. **过渡版本**先增加 `spool config migrate`：读旧 `init.lua` → 用现有 `lua_document(source, chunk)` 求值成 `ConfigValue` → 用现有 `render(&value, ConfigFormat::Toml)` 渲染 → 写 `config.toml`。这是「求值 + 渲染」，不是 AST 翻译；渲染契约保证输出能被同一 TOML 前端解析回同一棵树，所以配置值无损（`1/3` 变成字面量 `0.3333333333333333`），只丢 Lua 注释与中间计算过程。
2. **随后删除 Lua 前端/运行时与 mlua 依赖**，随包默认改成 `default.toml`，`migrate` 作为过渡命令同时移除。未迁移的用户仍会在启动/CLI 看到 `init.lua` 诊断兜底，指向文档中的手动迁移说明。

用户配置发现顺序改为 `config.toml` > `config.yaml` > `config.yml` > `config.json`；`config show` 默认输出 TOML，`--format` 只接受 `json|toml|yaml`。

## 现状盘点表

下表是决策级汇总，**逐行 file:line 见 [inventory.md](./inventory.md)**。「处数」指 2026-11-27 全仓 `grep -rniE '\blua|init\.lua'` 的匹配行数；盘点基线不含新增的过渡命令。

### Production 代码与依赖

| 引用点（file:line 代表） | 处数 | 删 / 改 / 留 | 目标 |
| --- | --- | --- | --- |
| `Cargo.toml:15`、`crates/spool-config/Cargo.toml:10` | 2 | 删（票 02） | 移除 `mlua` workspace 与 crate 依赖（含 vendored Lua 5.4.7）。 |
| `crates/spool-config/src/lua.rs` 全文 | 58 | 改 → 删 | 票 01 复用 `lua_document` 做迁移；票 02 删除 `LuaRuntime`、sandbox、双预算、`lua_document` 与 `lua::tests`，同时移除 `migrate` 命令。 |
| `crates/spool-config/src/lib.rs:3,12` | 2 | 改 | 模块文档/声明最终只剩三种数据前端。 |
| `crates/spool-config/src/parse.rs`（14、23、37、89、97-125 等） | 83 | 改 | `ConfigFormat` 最终去 `Lua`；`from_name("lua")` 返回 `None`；`load_value` 三分支；默认入口不再写死 `ConfigFormat::Lua`/`config.lua`/`default.lua`；Lua 专属测试与 parity 的 Lua 腿删除。 |
| `crates/spool-config/src/files.rs`（12、15-21、39-60、70-90、204、266） | 32 | 改 | 默认资源 `default.toml`；候选顺序去 `init.lua`；`primary`/`user_config_path`/`selected_format` 默认 `config.toml` + `Toml`；`bundled_source` 直接渲染 TOML；错误文案/占位名同步。 |
| `crates/spool-config/src/render.rs:18-19,51,61`、`value.rs:5,30,87`、`yaml.rs:22,94` | 9 | 改 | 票 01 复用 `render(..., Toml)`；票 02 删除 `Lua` 渲染分支、改写 Lua 表/空 chunk 注释。 |
| `crates/spool-config/resources/default.lua` | 1 文件 | 删 → 新建 `default.toml` | 50 条 `chord =` 逐条等价搬运；`ratioPresets` 写十进制字面量。 |
| `crates/spool-cli/src/config.rs:13,110,115`、`crates/spool-cli/src/lib.rs:1216,1223` | 5 | 改 | 票 01 增加 `config migrate` usage；票 02 改为 `--format json|toml|yaml`、`show` 默认 TOML，移除 `migrate` 与 lua 文案。 |
| `crates/spool-daemon/src/{hotkey_router.rs:132,profile_store.rs:235}`、`crates/spool-domain/src/keybinding.rs:774` | 3 | 改 | 测试名/路径/注释改为数据格式口径。 |

### 测试、runner 与护栏

| 引用点 | 处数 | 删 / 改 / 留 | 目标 |
| --- | --- | --- | --- |
| `crates/spool/tests/config_cli.rs` | 11 | 改 | usage、`format: toml`、默认文件逐字节断言、fixture 全部 TOML；补「旧 `init.lua` 不被普通命令读取」断言；票 01 在此增加 migrate 测试。 |
| `crates/spool-platform/src/bin/spool_system_probe/*.rs`（6 文件） | 16 | 改 | fixture 写 `config.toml`，TOML 语法；`hotkeys.rs:223` 注释同步。 |
| `scripts/test-e2e.py` | 28 | 改 | `SPOOL_CONFIG_PATH` 临时文件改为 `config.toml`；`format: toml`；默认文件逐字节断言；Lua 专用错误用例随求值器删除，改为 TOML 语法/类型/非法 chord 用例；docstring 去掉「Lua configuration」。 |
| `scripts/check-workspace:14` | 1 | 改（同一提交） | `EXPECTED_DEPS["spool-config"]` 移除 `("mlua", "normal")`。 |
| `scripts/check-doc-contracts:13-15,54-55` | 5 | 改（同一提交） | `DEFAULT_KEYS` 指向 `default.toml`，`{ chord =` 正则适配 TOML；旧 spec/ADR 的 50 条数字契约决定保留或解除（票 04）。 |
| `.scratch/rust-core-rewrite/test-ledger.toml`（`luaconfigtests-1`、`luaruntimetests-1` 等 9 行） | 9 | 改（同一提交） | 票 02 删除/改名测试时在同一提交写明替代 evidence；`phase = "complete"` 保持或按 guard 要求调整。 |
| `scripts/real-machine-regression:176` | 1 | 留 | `Evaluate` 含 `lua` 子串的误报，不是 Lua 配置引用。 |

### 用户文档与历史资料

| 引用点 | 处数 | 删 / 改 / 留 | 目标 |
| --- | --- | --- | --- |
| `README.md` | 7 | 改 | 候选顺序、`show --format`、配置示例 lua fence、`多前端配置` bullet、目录树、历史 spec 链接；票 01 增加过渡期 `config migrate` 说明，票 04 移除。 |
| `GLOSSARY.md` | 10 | 改 | 删「Lua Sandbox」，改「init.lua（用户配置）」为 `config.toml`，候选顺序与「前端」定义改三格式。 |
| `AGENTS.md:7,79` | 2 | 改 | 架构描述去「Lua 配置」；测试规则举 `config.toml`。 |
| `docs/adr/0036-...md` | 14 | 改（顶部追加修订指针） | 标注被 ADR-0037 修订；原文保留为历史设计记录。 |
| `docs/agents/command-flow.md:48`、`docs/agents/real-machine-regression.md`、`docs/adr/0007-...md:14` | 9 | 改 | 默认文件路径与 fixture 写法。 |
| `docs/adr/0009-...md:23`、`docs/reference/window-move-without-animation.md:263,270,444`、`docs/third-party/LUA-LICENSE.txt` | 5 | 留（历史 / 非配置语义） | 历史否决理由、Hammerspoon 自己的 Lua、第三方许可证历史记录；实现票可决定是否清理许可证文件。 |
| `.scratch/` 既有 spec / 票 / 报告 | 268 | 留（历史） | 已 resolved 的决策记录不回填改写；新决定由本 spec + ADR-0037 指向。例外：`test-ledger.toml` 见上。 |

### 盘点口径核对

- 主 grep 合计 **559 行 / 96 文件**：`crates/` 219、`scripts/`（不含 `.py`）34、`docs/` 15（含 ADR/agents/reference）、`.scratch/` 268、`README.md` 7、`GLOSSARY.md` 10、`AGENTS.md` 2、`Cargo.toml` 1、其它 3。
- `scripts/test-e2e.py` 另有 28 行，主 grep 未含 `.py`，合计 **587 行**。
- 其中与生产配置前端直接相关、必须删或改的约 **190 行**；历史 `.scratch` 约 268 行保持不动。

## 用户故事

1. 作为一个只想改一个数值的用户，我想要写 `config.toml` 而不是学习 Lua 脚本，以便配置就是数据。
2. 作为一个用 YAML/JSON 的用户，我想要三种格式仍是一等前端，以便继续用我熟悉的工具生成配置。
3. 作为一个新用户，我想要 `spool config show` 默认打印 TOML，以便直接复制成起点。
4. 作为一个想看其它格式的用户，我想要 `--format json|toml|yaml` 渲染同一份随包默认，以便按需要选格式。
5. 作为一个已有真实 `init.lua` 的用户（比如 owner），我想要 `spool config migrate` 把值搬到 `config.toml`，以便升级后不丢我的键位和数值。
6. 作为一个迁移用户，我想要 `1/3` 变成 `0.3333333333333333` 字面量，以便新配置仍是纯数据且逐值等价。
7. 作为一个已有 `config.toml` 的用户，我想要 `config migrate` 默认拒绝覆盖，以便不会静默毁掉现有配置；我显式 `--force` 时才覆盖并自动备份。
8. 作为一个迁移用户，我想要输出摘要告诉我来源、目标和保留的键数，以便确认迁移真的发生了。
9. 作为一个 Lua 写错的用户，我想要 `config migrate` 给出明确的语法/运行时错误诊断且不写目标文件，以便我能修正后重试。
10. 作为一个重视原文件的用户，我想要迁移只读取 `init.lua`、永不改写或删除它，以便随时可以对照或回滚。
11. 作为一个没赶上过渡版本的用户，我想要启动时仍看到「Lua 配置已移除」的诊断与文档出路，以便知道为什么旧文件不生效。
12. 作为一个担心配置被覆盖的用户，我想要 Spool 永不自动创建或改写我的配置文件，以便只有显式命令才写盘。
13. 作为一个从 `1/3` 迁移的用户，我想要默认里的比例已经写成十进制字面量，以便我不必自己算或引入表达式解析。
14. 作为一个写错 TOML 语法的用户，我想要 `config check` 给出精确行列与字段路径的错误，以便定位问题。
15. 作为一个值非法的用户，我想要整份配置回退到内置默认并看到 stderr 错误，以便不会带着半套配置运行。
16. 作为一个多候选文件的用户，我想要按 `config.toml` > `config.yaml` > `config.yml` > `config.json` 选一个并看到被忽略者的诊断，以便知道哪份生效。
17. 作为一个脚本化检查的用户，我想要 `config path` 第一行仍只打印路径、第二行打印 `format: toml`，以便现有 `head -1` 脚本不破。
18. 作为一个想重置的用户，我想要 `config reset` 备份旧文件、写出 TOML 默认并提示重启，以便能安全回退。
19. 作为一个使用真机 probe 的开发者，我想要 fixture 写临时 `config.toml`，以便确定性测试与真机脚本都走新路径。
20. 作为一个读文档的开发者，我想要术语表、README、ADR、命令流文档一致地说三种格式，以便不再被旧 Lua 承诺误导。
21. 作为一个审计依赖的用户，我想要 `mlua` 与 vendored Lua 从 Cargo 依赖消失，以便构建产物不再含解释器。
22. 作为一个维护测试台账的人，我想要删除 Lua 测试时账本同步记录替代 evidence，以便确定性覆盖可追溯。
23. 作为一个未来想加新格式的用户，我想要前端仍是「解析成同一棵 `ConfigValue`」的小接口，以便新增格式不用碰校验器。

## 实现决策

### 迁移：求值 + 渲染，不做 AST 翻译

- 新增过渡命令 `spool config migrate`：
  1. 读 `~/.config/spool/init.lua`（或显式 `--from <path>`）的源码；
  2. 调用现有 `lua_document(source, chunk_name)` 得到 `ConfigValue`；
  3. 用同一校验器验证这棵树，保证写出的文件能被新前端加载；
  4. 调用现有 `render(&value, ConfigFormat::Toml)` 渲染；
  5. 原子写 `~/.config/spool/config.toml`（或 `--to <path>`）。
- **不写 AST 翻译器、不写 Lua→TOML 语法转换器**。现有两个 seam 已经把值无损搬过去：`render.rs` 的契约是渲染结果能被同一前端解析回同一棵树，且 `files.rs` 已有「Lua 默认渲染成各格式后逐字段相等」的测试先例。
- 损失仅限：Lua 注释、变量/表复用、中间算式（`1/3` 变成 `0.3333333333333333`）、被 `lua_document` 忽略的未知顶层全局。摘要中的「保留的键数」按最终 `ConfigValue` 顶层字段数计算，用户可据此发现缺失。
- 安全约束：只读取 `init.lua`，绝不改写/删除它；目标已存在时默认拒绝并退出非零，`--force` 才覆盖且先把旧目标备份成 `.bak`。成功输出摘要：来源、目标、保留的键数；Lua 语法/运行时错误给带 `init.lua:<line>` 的明确诊断且不写目标。
- **过渡命令生命周期**：`migrate` 只在移除 Lua 之前的那一个过渡版本存在；票 02 删除 Lua 时一并删除 `migrate` 及其 `mlua` 依赖，避免出现「Lua 已删但命令还在」的死代码。

### 默认格式、文件发现与随包默认

- 最终默认格式 **TOML**；默认用户文件 `~/.config/spool/config.toml`；随包默认 `crates/spool-config/resources/default.toml`（唯一运行时默认）。
- 候选顺序：`config.toml` > `config.yaml` > `config.yml` > `config.json`。首个存在者胜出，其余打印「ignored … higher priority」诊断；多份不合并；文件缺失时不创建。`init.lua` 从不参与发现。
- 三种前端仍各自解析成同一棵 `ConfigValue`，共用同一个校验器；`schemaVersion` 语义不变（见下）。
- 最终 `ConfigFormat` 只保留 `Json`/`Toml`/`Yaml`；`from_name("lua")` 返回 `None`，`.lua` 文件不再是可识别候选。过渡版本内 `ConfigFormat::Lua` 仍可存在以支撑 `migrate`。

### 空表（`EmptyTable`）：迁移拒绝，删除前需补 schema-aware 映射

Lua 的 `keys = {}`（`default.lua` 文档化的合法写法）求值后是 `ConfigValue::EmptyTable`，而 `render` 刻意拒绝空表（`{}` 与 `[]` 歧义，`render.rs`）。票 01 的处理是**带字段路径报错、不写目标文件**，不改渲染器契约；owner 的 `init.lua` 里没有空表，实际迁移不受影响。

删除 Lua 之前必须补一张票：按字段的 schema 把已知空表映射成确定的形状（`keys = {}` → `[]`，`windowRules = {}` → `{}`…），未知路径的空表仍然拒绝迁移。否则 `keys = {}` 这类合法配置永远迁不过来。

### 旧 `init.lua`：`init.lua` 诊断是兜底，不是唯一出路

- 事实：owner 的 `~/.config/spool/init.lua` 是 2748 字节真实配置，另有多个 `.bak`。硬断会让它立即失效，所以票 01 先交付能保住值的 `migrate`。
- 票 02 删除读取路径后，`init.lua` 不再被普通命令或 daemon 读取、不再参与发现；其存在不阻止其它候选加载。
- 启动/CLI 检测到 `~/.config/spool/init.lua` 时仍打印一条明确诊断（例如 `spool: init.lua is no longer read; Lua config support was removed. Migrate with a transition build of spool or see the config migration guide; your file was not modified.`），只打印一次，不修改文件。过渡版本里的提示可直接建议 `spool config migrate`；命令移除后提示改为指向文档/手动出路。
- `config reset` 仍只写默认文件；推荐路径是 `config.toml`。

### CLI 行为

| 命令 | 新行为（过渡版本 → 最终） |
| --- | --- |
| `config migrate`（仅过渡版本，票 01 → 02 移除） | 读旧 `init.lua` → `lua_document` → 校验 → `render(Toml)` → 写 `config.toml`；目标存在默认拒绝、`--force` 覆盖并备份；输出来源/目标/键数摘要；错误不写盘。 |
| `config path` | 第一行选中文件路径（不变），第二行 `format: toml|json|yaml`；无候选时打印 `config.toml` + `format: toml`；旧 `init.lua` 单独诊断。 |
| `config check` | 按选中文件格式解析+校验，只读；缺失文件仍报 `no config file at …` 并退出 1；成功打印 `ok`。过渡版本也不把 `init.lua` 当候选。 |
| `config effective` | 按选中文件格式加载，打印 config 路径、格式、动画字段、`keys` 数与规则摘要；不再出现 `format: lua`。 |
| `config reset` | 备份现有默认文件（若存在）为 `.bak`，写出 `default.toml` 全文，提示重启；`init.lua` 不被自动覆盖或删除。 |
| `config show` | 默认打印 TOML 随包默认；过渡版本 `--format json|toml|yaml|lua` 仍工作（服务于迁移）；最终 `--format lua` 报 unknown format 且退出 1。 |

### 算术与字面量

- `default.toml` 的 `ratioPresets` 写 `[0.2, 0.3333333333333333, 0.382, 0.5, 0.618, 0.6666666666666666, 0.8]`；不引入表达式解析器，也不保留 Lua 算式作为字符串。`config migrate` 复用求值结果，同样产出这些字面量。
- 对外文档里的等价片段同步为十进制；校验器仍要求严格递增且 `0.1..=0.9`。

### `schemaVersion`

- 保持 `1`，本次不改。它描述规范配置文档的 schema，而非前端格式；移除一个前端不改变其字段形状、默认值或校验规则，避免让现存 JSON/YAML/TOML 用户无缘无故失效。若将来字段结构变了，另开 ADR/票升版本。

### ADR 形式

- **新建 ADR-0037** 记录 owner 决定，并在 ADR-0036 顶部加一行修订指针。理由：ADR-0036 是已发布的四前端设计记录，直接改写它的正文会抹掉「为什么曾保留 Lua」的推理；新 ADR 保留历史与修订链，符合 `docs/agents/domain.md` 的单上下文 ADR 实践。

### 不变的部分

- 整份回退语义、未知顶层字段忽略、`keys` 非法报错、配置只在启动时读一次、不自动创建文件。
- `windowRules` 纯数据 schema、唯一校验器、`rules list` 与 `config effective` 输出契约。
- 真机 case 与 `## Current HEAD Evidence` 不在本 spec 范围；实现票只改 fixture 写法，不新增真机运行承诺。

## 测试决策

- **好测试**只看外部行为：migrate 写入的 TOML 能被新前端读回同一棵树、目标存在时的拒绝与 `--force` 备份、摘要键数、语法/运行时错误不写盘；文件路径与格式输出；三格式解析结果逐字段相等；硬断后 `init.lua` 诊断仍在。不测 `ConfigFormat` 枚举内部或渲染器私有函数。
- **seam**：复用现有 `lua_document(source, chunk) → ConfigValue`、`render(&ConfigValue, ConfigFormat::Toml)`、`load_document(...) → validate(...)` 与 CLI 进程 seam（`config_cli.rs`、`scripts/test-e2e.py` 的 `config surface`）。不新建解析 seam。
- **模块**：票 01 测 `spool-config` 的求值/渲染组合 + `crates/spool` 的 `config_cli` 进程测试；票 02/03/04 测 `spool-config`（三格式 parity）、`spool-cli`（usage/子命令）、`spool-daemon` hotkey router、`spool-platform` probe fixture、e2e `config surface`。
- **先例**：`bundled_source(ConfigFormat::Toml)` 与 `files.rs` 的「默认渲染成各格式后逐字段相等」证明求值+渲染路线；`cargo test -p spool-config`、`cargo test -p spool --test config_cli`、`./scripts/test-e2e`。四格式 parity 在票 02 删 Lua 腿后保留 JSON/TOML/YAML 三腿。
- **台账**：删除/改名的测试必须在同一提交更新 `.scratch/rust-core-rewrite/test-ledger.toml`，写明可执行替代 evidence；`./scripts/check` 必须绿。
- **分层**：票内只跑受影响 crate（AGENTS.md Engineering rules）；全量 CI 在票 04 收尾提交跑一次。

## 不在范围内

- 不写实现代码，不改 `crates/`、`scripts/`、Swift；本轮只产出文档。
- 不跑真机、不占桌面；不新增 `待人工验收` 项。
- 不动 #108 / #109 的代码路径；不做配置热重载、新 UI 或其它 item。
- 不回填改写 `.scratch/` 中已 resolved 的历史 spec/票（除 `test-ledger.toml` 这一护栏）。
- 不做 AST / 保留注释的转换；不长期保留 Lua 前端。`migrate` 是过渡命令，不是新常驻能力。
- 不决定第三方 Lua 许可证文件的最终清理方式（留给实现票按 guard 结果处理）。

## 阻塞图

```
01（spool config migrate：求值 + 渲染，过渡命令）
        ↓
02（删 Lua 前端 + 默认改 TOML + 同时删 migrate，`Blocked by: 01`）
        ↓
03（旧 init.lua 启动诊断兜底，`Blocked by: 02`）
        ↓
04（CLI / 文档 / 测试收尾 + spec 收尾提交，`Blocked by: 02, 03`）
```

01 独立可开工，且必须先交付——owner 的真实 `init.lua` 不能先失效。02 依赖 01（迁移路径先可用，删除才能安全进行）。03 依赖 02（诊断是删除后的兜底）。04 依赖 02 + 03（CLI/文档/测试须 Reflect 最终形态）。

## 补充说明

- Owner 的推荐默认值已写入本 spec；若 open questions 被覆盖，先改 spec 与 ADR，再动票。
- 连续 review 若发现新的跨模块问题类，按 `docs/agents/feature-slices.md` 停止打补丁并重新切片。
