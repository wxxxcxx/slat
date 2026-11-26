# Lua 配置引用盘点（机器可读基线）

> 本文件是 [spec.md](./spec.md)「现状盘点表」的逐行原始清单，写 spec 时按此处归类；实现 worker 以最新的 `grep` 结果为准，本文件是本次决策时点的快照。
>
> 采集命令（仓库根，2026-11-27，分支 `wxxxcxx/spec-110-drop-lua` @ `1f3053e6`）：
>
> ```sh
> grep -rniE '\blua|init\.lua' --include='*.rs' --include='*.toml' --include='*.md' \
>   --include='*.swift' --include='*.sh' --include='*.yml' --include='*.yaml' \
>   --include='*.json' --exclude-dir=.git --exclude-dir=.build --exclude-dir=target .
> ```
>
> 结果：**559 行 / 96 文件**。另有 `scripts/test-e2e.py` 28 行（`.py` 不在上面的 include 列表中），单独记在「测试 runner」一节。

## 决策背景（2026-11-27 修订）

- owner 自己的 `~/.config/spool/init.lua` 是 **2748 字节的真实自定义配置**，另有多个 `.bak`；纯硬断会让它立即失效。
- 因此本盘点分两阶段执行：票 01 先增加过渡命令 `spool config migrate`（复用 `lua_document` + `render(Toml)` 搬值），票 02 再删除 Lua 前端/依赖与 `migrate`。下表的「删」指最终状态；过渡版本中 `lua.rs`/`render.rs`/`mlua` 仍存在以服务迁移。

## 归类口径

- **删**：Lua 前端/运行时/资源/依赖本体，连同只为 Lua 存在的测试与护栏条目（含过渡命令 `migrate`，随删除票一起移除）。
- **改**：仍存在的模块/文档/测试，但对 Lua 的引用要改写为三种纯数据格式的口径。
- **留（历史）**：已 resolved 的旧 spec / 票 / 历史报告。它们是决策时点的记录，改写会篡改历史；由本 spec 的链接和 ADR 指向新决定。
- **留（非配置语义）**：Hammerspoon 的 Lua 引用、Lua 第三方许可证的历史记录等，不属于 Spool 配置前端。

## Production 代码与依赖（必须删 / 改）

| 位置（file:line） | 处数 | 归类 | 说明 |
| --- | --- | --- | --- |
| `Cargo.toml:15` | 1 | 删 | workspace 依赖 `mlua = { version = "=0.10.5", features = ["lua54", "vendored"] }`，随 Lua 前端一起移除。 |
| `crates/spool-config/Cargo.toml:10` | 1 | 删 | `mlua.workspace = true`。 |
| `crates/spool-config/src/lua.rs` 全文（501 行；58 处命中） | 58 | 用→删 | 票 01 复用 `lua_document` 做迁移求值；票 02 删除 `LuaRuntime`、sandbox、双预算、`lua_document`、Lua→`ConfigValue` 转换、8 个 `lua::tests`。 |
| `crates/spool-config/src/lib.rs:3,12` | 2 | 改 | 模块文档与 `mod lua;`。 |
| `crates/spool-config/src/parse.rs` | 83 | 改 | `ConfigFormat::Lua`、`from_name("lua")`、`load_value` 分支（89）、`parse_source`/`parse_bindings`/`load_from_source`/`load_document`/`bundled_document` 写死的 Lua（97/101/105/125），以及约 70 行 Lua 测试常量与用例。核心改法：默认入口走 TOML（`config.toml`），`parse_source` 保留但改语义/改名由实现票决定。 |
| `crates/spool-config/src/files.rs` | 32 | 改 | `DEFAULT_SOURCE = include_str!("../resources/default.lua")`（12）、`CONFIG_FILE_NAMES` 首项 `init.lua`（16）、`primary`（39/96）、`selected_format` 默认 Lua（55-60）、`bundled_source` 的 Lua 自渲染分支（70-78）、`user_config_path`（90）、`format_for_file` 的错误文案（204）、`atomic_write` 的占位文件名（266）、8 处测试 fixture 的 `init.lua`。 |
| `crates/spool-config/src/render.rs:18-19,51,61` | 4 | 用→改 | 票 01 复用 `render(..., ConfigFormat::Toml)` 把 Lua 求值结果渲染成 TOML（渲染契约保证可解析回同一棵树）；票 02 删除 `ConfigFormat::Lua => Err(...)` 分支，两条解释 Lua 空表歧义的注释改写。 |
| `crates/spool-config/src/value.rs:5,30,87` | 3 | 改 | `EmptyTable` 与「未知 Lua 全局被忽略」的注释改成三种数据格式口径。 |
| `crates/spool-config/src/yaml.rs:22,94` | 2 | 改 | 注释「empty Lua chunk」改成「空 TOML/YAML 文档」。 |
| `crates/spool-config/resources/default.lua` 全文（126 行；未计入上面按词命中） | 1 文件 | 删+替换 | 由 `resources/default.toml` 取代；50 条 `chord =` 保持不变；`ratioPresets` 的 `1/3`/`2/3` 写成 `0.3333333333333333`/`0.6666666666666666`。 |
| `crates/spool-cli/src/config.rs:13,110,115` | 3 | 改 | 票 01 增加 `config migrate` usage；票 02 改 `--format lua|json|toml|yaml` → `--format json|toml|yaml`；`show` 默认 TOML；错误文案删 `lua`，移除 `migrate`。 |
| `crates/spool-cli/src/lib.rs:1216,1223` | 2 | 改 | 顶层 usage 文案同上（过渡期含 `migrate`，最终移除）。 |
| `crates/spool-daemon/src/hotkey_router.rs:132` | 1 | 改 | 测试函数名 `lua_configuration_reaches_the_canonical_command_request` 与所测路径，改名为数据格式口径。 |
| `crates/spool-daemon/src/profile_store.rs:235` | 1 | 改 | 测试 fixture 路径 `/tmp/home/.config/spool/init.lua` → `config.toml`。 |
| `crates/spool-domain/src/keybinding.rs:774` | 1 | 改 | 注释「Lua parser still…」同步为数据格式口径。 |

## 测试与 runner（必须改）

| 位置 | 处数 | 归类 | 说明 |
| --- | --- | --- | --- |
| `crates/spool/tests/config_cli.rs` | 11 | 改 | usage 常量、`format: lua` 期望、`show` 与 `default.lua` 对比、`init.lua` fixture（33/210-231）、重置断言。 |
| `crates/spool-platform/src/bin/spool_system_probe/{engine_loop,hotkeys,interaction,restore,rules,split_space_move}.rs` | 16 | 改 | probe fixture 全部写临时 `init.lua`，改为写 `config.toml` 并用 TOML 语法（`keys = [{ chord = ..., action = ... }]` 等）；`hotkeys.rs:223` 的 `bundled_default.lua` 注释同步。 |
| `crates/spool-config/src/lua.rs` 之外的 `#[cfg(test)]` 里的 Lua 用例 | 见上各行 | 改 | `parse.rs`/`files.rs`/`render.rs` 的 Lua 专属断言（含四格式 parity 中 Lua 一腿）删除或改成三格式 parity，保留等价行为覆盖；删除/改名测试前同步 `test-ledger.toml`。 |
| `scripts/test-e2e.py`（28 行） | 28 | 改 | `SPOOL_CONFIG_PATH` 临时路径、`config surface` 断言 `format: lua`、与 `default.lua` 逐字节比较、三类 Lua 专用错误用例（语法/运行时/预算）、docstring。 |
| `.scratch/rust-core-rewrite/test-ledger.toml` | 9 | 改（同一提交） | `phase = "complete"` 账本：删除 Lua 专属 suite 时必须写可执行替代 evidence；`luaconfigtests-1` 的 `replacement` 指向 parse/files、`luaruntimetests-1` 的 `replacement` 直指 `crates/spool-config/src/lua.rs`（整文件删）。 |
| `scripts/check-workspace:14` | 1 | 改（同一提交） | `EXPECTED_DEPS["spool-config"]` 的 `("mlua", "normal")`。 |
| `scripts/check-doc-contracts:13-15,54-55` | 5 | 改（同一提交） | `DEFAULT_KEYS` 指向 `default.toml`；`check_default_key_contract` 的 `{ chord =` 正则需适配 TOML inline table；`ADR_KEYS`/`LUA_SPEC` 与 50 条数字断言决定旧文件要保留还是迁移。 |
| `scripts/real-machine-regression:176` | 1 | 留 | 命中来自 case 描述里的单词 "Evaluate"（`Evaluate` 含 `lua` 子串），不是 Lua 配置引用；无需改。 |

## 用户文档（必须改）

| 位置 | 处数 | 归类 | 说明 |
| --- | --- | --- | --- |
| `README.md` | 7 | 改 | 配置候选顺序、`show --format` 用法、配置示例（lua 代码块）、多前端 bullet、目录树、历史 spec 链接。 |
| `GLOSSARY.md` | 10 | 改 | 「init.lua（用户配置）」「Lua Sandbox」「前端」等条目与候选顺序；保留术语「规范配置文档」，删沙箱条目。 |
| `AGENTS.md:7,79` | 2 | 改 | 架构描述去掉「Lua 配置」；测试规则举的 `init.lua` 改为 `config.toml`。 |
| `docs/adr/0036-config-normalizes-to-a-plain-data-document.md` | 14 | 改 | 追加修订说明：Lua 前端移除；本任务由新 ADR-0037 承载，并给 0036 顶部加指向修订的指针。 |
| `docs/agents/command-flow.md:48` | 1 | 改 | 默认文件路径。 |
| `docs/agents/real-machine-regression.md` | 7 | 改 | `init.lua` fixture 的 Method 描述改为临时 `config.toml`；`## Current HEAD Evidence` 不属本 spec 的任务。 |
| `docs/adr/0007-focus-wrapping-defaults-off.md:14` | 1 | 改 | 文件路径。 |
| `docs/adr/0009-geometry-value-types-live-beside-config.md:23` | 1 | 留（历史） | 讲旧 Swift `LuaConfigFile` 的否决理由，属历史 ADR 正文；不改。 |
| `docs/reference/window-move-without-animation.md:263,270,444` | 3 | 留（非配置语义） | Hammerspoon 自己的 Lua 侧动画与 `window.lua` 链接，与 Spool 配置无关。 |
| `docs/third-party/LUA-LICENSE.txt` | 1 文件 | 留（历史） | 记录 vendored Lua 的历史许可证；依赖删掉后可由实现票决定是否删除，本 spec 不承诺。 |

## 历史 `.scratch`（默认留，不回填改写）

共 **268 行 / 约 63 文件**，主要集中处：

- `.scratch/lua-config/spec.md`（26 行）：`tatus: resolved` 的历史规格；含沙箱双预算、`default.lua`、50 条快捷键、旧 `spool.setup{}` 不迁移决定。现行 doc contract 还在校验它的 50 条数字，实现票必须决定是保留为历史档案并同步 guard，还是改写并解除 contract（见票 04）。
- `.scratch/window-rules/spec.md`（31 行）+ 票 01（11）/02（5）+ `open-questions.md`（3）：Q12/Q13 的推荐已被本次 owner 决定覆盖，保留历史，由新 spec 与 ADR-0037 指向。
- `.scratch/architecture-reset/spec.md`（11）、`.scratch/rust-core-rewrite/spec.md`（17）/ `map.md`（7）/ `test-ledger.toml`（9）/ 票 15（4）：Rust 迁移期的历史台账；`test-ledger.toml` 例外，属于必须同步的护栏。
- `.scratch/backdrop-states/`（23）、`.scratch/container-commands/`（16）、`.scratch/manual-reconcile/`（13）、`.scratch/test-surface-deepening/`（14）、`.scratch/space-switch-animation/`（10）、其它零散（约 100 行）：已 resolved 的旧票/报告/研究笔记，不再改写。
- `.scratch/config-file-optional/spec.md:1`、`.scratch/chain-layout/spec.md:1`、`.scratch/floating-move/spec.md:1` 等：旧 spec/票的 Lua 表述，留作历史。

## 处数汇总（供交付报告引用）

| 区域 | Lua 引用行数 |
| --- | --- |
| `crates/` + `scripts/`（不含 `.py`）+ `docs/` | 248 |
| `README.md` + `GLOSSARY.md` + `AGENTS.md` + `Cargo.toml` | 20 |
| `.scratch/`（既有 spec / 票 / 报告） | 268 |
| `scripts/test-e2e.py` | 28 |
| **合计** | **587**（主 grep 559 + Python 28） |
