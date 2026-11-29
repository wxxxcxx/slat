# 工具纪律结构保证：仓库级 `.mcp.json` + sed/grep PreToolUse hook

**DEPRECATED（2026-11-29）：hook 拦截机制已全部撤除（含 sed/grep 分支），检索纪律改为 AGENTS.md「代码检索与分析」的提示词引导（优先顺序 + 限时降级）。本文件保留作历史记录，不再更新。`.mcp.json`（serena）仍在役。**

Status: ready-for-human
Blocked by: none
Requires: none
Evidence: none（本票为开发基础设施，验收为下方确定性用例表的真实执行输出，不含真机项）

## 目标

任何 Claude 会话（worker 或人）进 spool 仓库时：serena MCP 必然可用（仓库自带 `.mcp.json`）；`sed` / 裸 `grep` 作为检索命令被结构拦截——但仅当 ast-grep 真实存在时（ast-grep 不在才允许降级）。

## 交付物

| 文件 | 内容 |
| --- | --- |
| `.mcp.json` | `mcpServers.serena = { command: "uvx", args: ["serena-agent", "start-mcp-server"] }`，与本机现役 user-scope 配置一致 |
| `.claude/settings.json` | PreToolUse hook，matcher `Bash`，执行 `$CLAUDE_PROJECT_DIR/.claude/hooks/block-sed-grep.sh` |
| `.claude/hooks/block-sed-grep.sh` | `/bin/sh` + 系统工具（jq 优先、python3 兜底解析 JSON），不依赖 devshell |
| `AGENTS.md` | 「代码检索与分析」节新增 hook 存在与放行/拦截规则说明 |
| `.gitignore` | `.serena/`（serena 缓存目录，AGENTS.md 已要求不提交） |

## 拦截语义

- 命令**第一个有效词**（忽略 `VAR=value` env 前缀、`sudo`/`nice`/`command`/`time`/`env` 前缀、`cd` 链）是 `sed` 或 `grep` → exit 2 拒绝，stderr 给一行检索规则指引。
- 管道下游的 grep/sed（`otool -L x | grep -c …`、`… | sed 's/a/b/'`）放行——拦截的是「以 sed/grep 驱动的仓库检索」，不是文本过滤。
- `rg`、`ast-grep`、其余一切放行。（2026-11-29 扩展：见下方「扩展：rg 裸标识符拦截」）
- `command -v ast-grep` 失败 → 放行（降级模式）。
- stdin 为空 / JSON 解析失败 → 放行（fail-open）。

## 验收用例表（2026-11-28 真实执行，`sh /tmp/hook-acceptance.sh`）

| 用例 | 预期 | 结果 |
| --- | --- | --- |
| ast-grep 存在 + `sed -n '100,120p' file` | deny | ✅ exit=2，stderr 输出指引 |
| ast-grep 存在 + `grep -rn "foo" crates` | deny | ✅ exit=2 |
| ast-grep 存在 + `cd crates && grep -rn foo .` | deny（cd 链） | ✅ exit=2 |
| ast-grep 存在 + `cd crates; sed -n 1,5p file` | deny（分号紧贴） | ✅ exit=2 |
| ast-grep 存在 + `SPF=1 env FOO=bar sed -n 2p f` | deny（env 前缀） | ✅ exit=2 |
| ast-grep 存在 + `cargo test … \| grep -c test` | allow | ✅ exit=0 |
| ast-grep 存在 + `otool -L x \| grep -c /nix/store` | allow | ✅ exit=0 |
| ast-grep 存在 + `git log \| sed 's/a/b/'` | allow | ✅ exit=0 |
| ast-grep 存在 + `rg -n "foo" crates` | allow | ✅ exit=0 |
| ast-grep 存在 + `ast-grep scan` / `git log` / `cargo build` / `echo … && grep …` | allow | ✅ exit=0 |
| ast-grep 不存在（PATH 无 ast-grep）+ `sed -n …`、`grep -rn …` | allow（降级模式） | ✅ exit=0 |
| 空 stdin | allow（fail-open） | ✅ exit=0 |
| 非法 JSON | allow（fail-open） | ✅ exit=0 |
| JSON 无 command 字段 | allow（fail-open） | ✅ exit=0 |

合计 18/18 通过（票据要求的 7 行用例表逐条覆盖并加 6 条边界）。

## 补充验证

- `jq . .mcp.json .claude/settings.json` 均通过（合法 JSON）。
- `sh -n .claude/hooks/block-sed-grep.sh` 语法检查通过。
- jq 不可用时 python3 兜底路径实测：伪造 PATH（无 jq、有 python3/cat/sed/ast-grep），`grep -rn foo crates` → exit 2，`rg -n foo .` → exit 0。
- `HOME=<fresh> claude mcp list`（仓库目录下）显示 `serena: uvx serena-agent start-mcp-server - ⏸ Pending approval`，证明仓库级 `.mcp.json` 被 Claude Code 识别为 project-scope 配置（fresh HOME 下无 user-scope 配置干扰；approval 提示即 Claude Code 首次信任项目 MCP 的标准流程）。
- `./scripts/check`：通过（exit 0）。rebase 前的树与 `git rebase refs/heads/main` 后的最终树各跑一次，均绿。

## Comments

## 扩展：rg 裸标识符拦截（2026-11-29）

rg 是 sed/grep 之后最后一个未设闸的检索路径：worker 用 `rg "SomeSymbol"` 做符号定位（违规）。同一 hook 脚本（`.claude/hooks/block-sed-grep.sh`，settings.json 不变）新增 rg 分支，前置条件不变（ast-grep 不在 → 全放行；JSON 解析失败 → fail-open）：

- 命令第一个有效词是 `rg`（含 cd 链、env 前缀之后；rg 领衔管道仍判定，管道下游 rg 仍放行）→ 提取 pattern（第一个非 flag 参数，`-e`/`--regexp` 的值或裸参数）。
- pattern 为裸标识符（`[A-Za-z_][A-Za-z0-9_]*`）、`::` 路径（`EngineCommand::Insert`、`Foo::Bar::Baz`、`::Foo`）、或 `|` 连接的同类形态 → deny（exit 2，stderr 指引 ast-grep/serena 与 `rg -F "<字面量>"`）。
- pattern 含空格/内部引号、显式 `-F`（含 `-nF` 类组合）、`-t md`/`--type=md`/`-g '*.md'` 类文档限定、或目标为日志/文档文件（`.log/.md/.txt/...`，使 `rg "deferred|refused" /tmp/spool.log` 这类日志字面量扫描合法）→ allow。
- `|` 连接的全纯标识符、无日志/文档目标 → deny（`Foo|Bar` 对源码是符号定位）；有 → allow。
- 其余拿不准的形态 → allow（宁漏拦不误拦）。
- 实现注记：connector 归一化从 `s/[;&|]/ ; /g` 收窄为 `s/[;&]/ ; /g`——引号内的 `|` 必须完整到达 pattern 判定；独立 `|` token 由 is_connector 处理，sed/grep 第一有效词逻辑不变（回归 C1–C14 全过）。
- 旧行 42 `rg -n "foo" crates` 用例在扩展后语义反转为 deny（`foo` 是裸标识符），属本扩展的预期政策变化。

### 扩展验收（2026-11-29 真实执行，`sh /tmp/hook-acceptance-rg.sh`，43/43 通过）

| 用例 | 预期 | 结果 |
| --- | --- | --- |
| `rg -n "PassOrigin" crates/` | deny | ✅ exit=2 |
| `rg -n "EngineCommand::Insert\|EngineCommand::SetSlotProfile" x.rs` | deny | ✅ exit=2 |
| `rg -l "TransitionScheduler" crates/ --type rust` | deny | ✅ exit=2 |
| `rg -n "stand-in resize deferred" crates/` | allow（带空格字面量） | ✅ exit=0 |
| `rg -F "layoutTransitionAnimation" .` | allow | ✅ exit=0 |
| `rg -n "deferred\|refused" /tmp/spool.log` | allow（日志目标） | ✅ exit=0 |
| `rg -t md "Slot" docs/` | allow（文档限定） | ✅ exit=0 |
| `cargo test \| rg failing`（管道下游） | allow | ✅ exit=0 |
| ast-grep 不存在 + 任一 rg | allow（降级模式） | ✅ exit=0 |
| 补充边界：`rg -e Sym`（deny）、`Foo::Bar::Baz`（deny）、`-g '*.md'`（allow）、`rg --files`（allow）、`rg -t rust Sym` 不误读 type 值（deny Sym）、伪造 PATH 无 jq 有 ast-grep → python3 兜底 deny（exit=2） | — | ✅ 全过 |
| 既有 sed/grep 用例（C1–C14）回归 | 与 round-1 一致 | ✅ 14/14 |

AGENTS.md「代码检索与分析」节同步更新 rg 规则；`./scripts/check` 通过（exit 0）。

### 补遗：引号形态复核与加固（2026-11-29 第二轮）

coordinator 在 main 树复测报 `rg -n "PassOrigin" …` exit 0。复现定位：其复测 harness 用字符串拼接生成 stdin JSON，命令内层引号未转义 → **非法 JSON** → jq/python3 解析双双失败 → 按契约 fail-open 放行（同一 harness 里无引号用例 JSON 合法 → 正常 deny，与观测完全一致）。真实 Claude Code 路径发送合法转义 JSON，原实现即 deny（`sh` 词元化不移除变量展开结果中的引号，`strip_quotes` 负责剥引号）。

顺带加固一个真实缺口：嵌套 shell 引用的命令在 hook 输入里含字面 `\"` 对（如 `rg -n \"Foo\" x`），strip_quotes 现在同时剥 `\"…\"` / `\'…\'` 外层 → deny。用例表 `/tmp/hook-retest-coord.sh` 12/12（含 coordinator 两条失败用例，stdin JSON 逐条打印可复测）；原 43 条 harness 仍 43/43。fail-open 对非法 JSON 放行是设计契约，不是漏洞。
