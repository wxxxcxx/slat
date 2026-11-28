#!/bin/sh
# PreToolUse (Bash) hook: block retrieval commands led by sed / bare grep.
#
# Policy (AGENTS.md 「代码检索与分析」): ast-grep for structural search, serena
# (MCP) for semantic search, Read for known line ranges, rg for plain text.
# sed / grep as the FIRST effective word of a Bash command are the legacy
# retrieval habits this hook intercepts. grep/sed DOWNSTREAM in a pipeline
# (e.g. `otool -L x | grep -c …`, `… | sed 's/a/b/'`) is text filtering, not
# retrieval, and passes through.
#
# Fail-open everywhere: if ast-grep is not installed (degradation mode), or
# the hook input cannot be parsed, the command is allowed. This hook must
# never block legitimate work — it only shapes habits when the sanctioned
# tools are actually available. Runs outside the devshell too: /bin/sh and
# system tools only.

input=$(cat)

# Extract tool_input.command. Prefer jq, fall back to python3; on any failure
# allow (fail-open).
command_str=""
if command -v jq >/dev/null 2>&1; then
    command_str=$(printf '%s' "$input" | jq -r '.tool_input.command // empty' 2>/dev/null) || command_str=""
elif command -v python3 >/dev/null 2>&1; then
    command_str=$(printf '%s' "$input" | python3 -c '
import json, sys
try:
    data = json.load(sys.stdin)
    print(data.get("tool_input", {}).get("command", ""), end="")
except Exception:
    pass
' 2>/dev/null) || command_str=""
fi
[ -n "$command_str" ] || exit 0

# Degradation mode: only enforce when ast-grep actually exists.
command -v ast-grep >/dev/null 2>&1 || exit 0

# Normalize attached connectors so `cd crates; sed …` splits like
# `cd crates ; sed …`. Applied to whole command; quoted connector chars
# inside later arguments may split too, which never affects the first word.
command_str=$(printf '%s' "$command_str" | sed 's/[;&|]/ ; /g')

is_connector() {
    [ "$1" = ";" ] || [ "$1" = "&" ] || [ "$1" = "|" ]
}

# Tokenize without globbing. Only the first effective word matters.
set -f
set -- $command_str

while :; do
    # Skip env prefixes (VAR=value, sudo, nice, command, time, env).
    while [ "$#" -gt 0 ]; do
        case $1 in
            [A-Za-z_]*=*) shift ;;
            sudo|nice|command|time)
                # Only a prefix when something follows it.
                if [ "$#" -gt 1 ]; then shift; else break; fi ;;
            env)
                # A prefix unless the next token is a connector
                # (`env | grep …` leads with env, not grep).
                if [ "$#" -gt 1 ] && ! is_connector "$2"; then shift; else break; fi ;;
            *) break ;;
        esac
    done
    # Stray connectors left by && || ; & chains.
    while [ "$#" -gt 0 ] && is_connector "$1"; do
        shift
    done
    [ "$#" -gt 0 ] || exit 0
    # Skip `cd <dir>` chains: `cd crates && sed …` still leads with sed.
    if [ "$1" = "cd" ]; then
        shift
        while [ "$#" -gt 0 ] && ! is_connector "$1"; do
            shift
        done
        continue
    fi
    break
done

first=${1:-}
if [ "$first" = "sed" ] || [ "$first" = "grep" ]; then
    echo "检索规则见 AGENTS.md「代码检索与分析」：结构定位用 ast-grep，语义定位用 serena（MCP），读已知行号区间用 Read 工具；纯文本检索用 rg" >&2
    exit 2
fi
exit 0
