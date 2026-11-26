# 01: `spool config migrate` —— 用求值 + 渲染把旧 `init.lua` 搬到 `config.toml`

Status: ready-for-agent
Blocked by: none
Requires: none

**需要构建：** 一个拥有真实 `init.lua`（owner 那份 2748 字节配置就是实例）的用户，运行 `spool config migrate` 后得到一份 `~/.config/spool/config.toml`，其中的键位、数值、规则与旧 Lua 求值结果逐值等价（`1/3` 写成 `0.3333333333333333`）；旧文件原封不动，目标已存在时不会被静默覆盖。这一步先于任何 Lua 删除交付，保证 owner 的配置不会先失效。本命令是过渡能力，删除票会把它一起移除。

- [x] 新增 `spool config migrate`：读取用户配置目录下的 `init.lua`（支持显式 `--from <path>` / `--to <path>` 以便测试与自定义路径），走 `lua_document(source, chunk_name)` → `ConfigValue` → 唯一校验器 → `render(&value, ConfigFormat::Toml)` → 原子写目标文件。
- [x] 写入前校验渲染结果能被 `ConfigFormat::Toml` 前端解析回同一棵树；校验失败时不写目标文件并给明确诊断（`ConfigValue` 中函数/闭包等非法值被拒）。
- [x] `ratioPresets` 的 `1/3`、`2/3` 渲染为 `0.3333333333333333` / `0.6666666666666666` 字面量，产出文件可被 `config check` / `config effective` 正常加载。
- [x] 默认目标 `~/.config/spool/config.toml` 已存在时拒绝覆盖并退出非零；显式 `--force` 才覆盖，且先把旧目标备份成 `.bak`。
- [x] 只读 `init.lua`：迁移前后文件字节不变、不被重命名或删除；输出摘要含来源、目标、保留的顶层键数。
- [x] Lua 语法错误与运行时错误（含预算触发）给出带 `init.lua:<line>` 的可执行诊断且退出非零、目标文件不存在。
- [x] CLI help 与 README 增加过渡期 `config migrate` 说明，明确它是过渡命令、将在 Lua 删除时移除。
- [x] 测试覆盖：owner 风格的完整配置（键位 + padding + 比例 + 窗口规则）、语法/运行时错误、目标存在拒绝与 `--force` 备份、摘要键数；使用临时目录，不依赖真实 `~/.config/spool`。
- [x] 票内跑受影响 crate 测试（`spool-config`、`spool-cli`、`spool`）与 `./scripts/check`；把结果计数写进汇报；不跑真机。

## Answer

Implement `spool config migrate` as evaluate-and-render with `--from` / `--to` / `--force` / `--json`. Round-trip through the TOML front-end before writing; validate the Lua tree with the single validator; reject ambiguous empty Lua tables with a field-path diagnostic (coordinator decision, 2026-11-27) and write nothing; never modify the source file.

Verification performed on branch `wxxxcxx/impl-110-t01-migrate` (all exit 0, no real-machine tests):

- `cargo test -p spool-config`: 98 passed, 0 failed (was 93 before 5 new migrate tests).
- `cargo test -p spool --test config_cli`: 13 passed, 0 failed (was 9 before 4 new migrate tests).
- `cargo test -p spool-config -p spool-cli -p spool` aggregate: 170 passed, 0 failed across all targets (98 + 55 + 13 + 3 + 1).
- `cargo fmt --all --check`: clean. `./scripts/check`: all structural guards passed.
- Owner-style fixture (50 chords, `padding`, `1/3` / `2/3`, `windowRules`) migrated to TOML: `config check` on the generated file prints `ok`; summary reports 10 preserved top-level keys, 50 keybindings and 1 window rule. First 20 generated TOML lines and the full summary are in the worker report to the coordinator.

The owner's real `~/.config/spool/init.lua` was only read (2748 bytes, sha256 prefix `809cedfd4b9c5966`, unchanged). `Status:` stays `ready-for-agent` pending coordinator review; this ticket has no `Requires:` profile, so no evidence JSON is required.
