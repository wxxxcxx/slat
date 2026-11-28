# 工具纪律结构保证：仓库级 `.mcp.json` + sed/grep PreToolUse hook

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
- `rg`、`ast-grep`、其余一切放行。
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
