#!/bin/sh
# PreToolUse (Bash) hook: block retrieval commands led by sed / bare grep,
# and rg invocations whose pattern is a bare identifier.
#
# Policy (AGENTS.md 「代码检索与分析」): ast-grep for structural search, serena
# (MCP) for semantic search, Read for known line ranges, rg for plain text.
# sed / grep as the FIRST effective word of a Bash command are the legacy
# retrieval habits this hook intercepts. rg as the first effective word is
# judged on its pattern: a bare identifier (incl. Foo::bar paths and |
# alternations of such forms) is symbol location, not text retrieval, and is
# denied too. Quoted literals with spaces or metachars, -F fixed strings,
# doc type filters (-t md / -g '*.md') and log/doc file targets pass.
# grep/sed/rg DOWNSTREAM in a pipeline (e.g. `otool -L x | grep -c …`,
# `cargo test | rg failing`, `… | sed 's/a/b/'`) is text filtering, not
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

# Normalize attached `;` and `&` connectors so `cd crates; sed …` splits like
# `cd crates ; sed …`. `|` is deliberately NOT rewritten: a quoted rg pattern
# like "Foo|Bar" must reach pattern judgment intact, and the token loop below
# already treats a standalone `|` as a connector via is_connector.
command_str=$(printf '%s' "$command_str" | sed 's/[;&]/ ; /g')

is_connector() {
    [ "$1" = ";" ] || [ "$1" = "&" ] || [ "$1" = "|" ]
}

# Strip one layer of surrounding double/single quotes (tokenization above
# does not do quote removal on variable expansions). Also handles the
# backslash-escaped form \"…\" (nested-shell-quoting commands reach the hook
# with literal backslash-quote pairs).
strip_quotes() {
    _v=$1
    case $_v in
        \\\"*) _v=${_v#\\\"}; _v=${_v%\\\"} ;;
        \\\'*) _v=${_v#\\\'}; _v=${_v%\\\'} ;;
    esac
    case $_v in
        \"*) _v=${_v#\"}; _v=${_v%\"} ;;
        \'*) _v=${_v#\'}; _v=${_v%\'} ;;
    esac
    printf '%s' "$_v"
}

is_identifier() {
    case $1 in
        [A-Za-z_]*)
            case $1 in
                *[!A-Za-z0-9_]*) return 1 ;;
                *) return 0 ;;
            esac ;;
        *) return 1 ;;
    esac
}

# A bare identifier or a ::-separated path of identifiers
# (EngineCommand::Insert, Foo::Bar::Baz, ::Foo).
is_symbol_form() {
    is_identifier "$1" && return 0
    case $1 in
        *::*) ;;
        *) return 1 ;;
    esac
    _oldIFS=$IFS
    IFS=:
    _sawident=0
    for _seg in $1; do
        # Adjacent colons (a::b) yield empty fields; :: is one separator.
        [ -n "$_seg" ] || continue
        if ! is_identifier "$_seg"; then
            IFS=$_oldIFS
            return 1
        fi
        _sawident=1
    done
    IFS=$_oldIFS
    [ "$_sawident" = 1 ] && return 0
    return 1
}

# Log / doc file targets make plain-word literal scanning legitimate rg use.
has_logdoc_target() {
    for _a in "$@"; do
        case $(strip_quotes "$_a") in
            *.log|*.md|*.markdown|*.txt|*.rst|*.adoc|*.org) return 0 ;;
        esac
    done
    return 1
}

# Decide whether the rg invocation's pattern is bare-symbol location.
# Returns 0 = deny, 1 = allow. Uncertain shapes allow (fail-open).
rg_pattern_is_symbol() {
    _pat=""
    _fixed=0
    _doc=0
    _valflag=""
    for _a in "$@"; do
        if [ -n "$_valflag" ]; then
            _v=$(strip_quotes "$_a")
            case $_valflag in
                f) _fixed=1 ;;
                e) [ -z "$_pat" ] && _pat=$_v ;;
                t)
                    case $_v in
                        md|markdown) _doc=1 ;;
                    esac ;;
                g)
                    case $_v in
                        *.md|*.markdown|*.txt|*.rst|*.adoc|*.org) _doc=1 ;;
                    esac ;;
            esac
            _valflag=""
            continue
        fi
        case $_a in
            -F) _fixed=1 ;;
            -[!-]*F*) _fixed=1 ;;
            -f|--file) _valflag=f ;;
            -e|--regexp) _valflag=e ;;
            -t|--type) _valflag=t ;;
            -T|--not-type) _valflag=v ;;
            -g|--glob|--iglob) _valflag=g ;;
            -m|--max-count) _valflag=v ;;
            -A|-B|-C|--context|--after-context|--before-context) _valflag=v ;;
            -r|--replace) _valflag=v ;;
            -M|--max-columns) _valflag=v ;;
            -j|--threads|-E|--encoding|--path-separator) _valflag=v ;;
            --type=*)
                case $_a in
                    --type=md|--type=markdown) _doc=1 ;;
                esac ;;
            --glob=*|--iglob=*)
                case ${_a#*=} in
                    *.md|*.markdown|*.txt|*.rst|*.adoc|*.org) _doc=1 ;;
                esac ;;
            --regexp=*) [ -z "$_pat" ] && _pat=${_a#--regexp=} ;;
            -e*) [ -z "$_pat" ] && _pat=${_a#-e} ;;
            -t*) case ${_a#-t} in md|markdown) _doc=1 ;; esac ;;
            -g*)
                case $(strip_quotes "${_a#-g}") in
                    *.md|*.markdown|*.txt|*.rst|*.adoc|*.org) _doc=1 ;;
                esac ;;
            -*) ;;  # other flags: taken as valueless here
            *) [ -z "$_pat" ] && _pat=$_a ;;
        esac
    done
    [ "$_fixed" = 1 ] && return 1
    [ "$_doc" = 1 ] && return 1
    [ -n "$_pat" ] || return 1
    _pat=$(strip_quotes "$_pat")
    [ -n "$_pat" ] || return 1
    case $_pat in
        *[\'\"]*) return 1 ;;   # quotes inside: literal-ish, fail open
        *" "*) return 1 ;;      # spaces: phrase / prose search
        *"	"*) return 1 ;;
    esac
    case $_pat in
        *"|"*)
            # |-joined group: deny only if EVERY part is a symbol form.
            # A ::path part is unambiguous code-symbol search; plain
            # identifier alternatives stay allowed when aimed at log/doc
            # files (deferred|refused over a log is literal scanning).
            _deny=1
            _haspath=0
            _oldIFS=$IFS
            IFS='|'
            for _part in $_pat; do
                if [ -z "$_part" ] || ! is_symbol_form "$_part"; then
                    _deny=0
                    break
                fi
                case $_part in
                    *::*) _haspath=1 ;;
                esac
            done
            IFS=$_oldIFS
            [ "$_deny" = 1 ] || return 1
            if [ "$_haspath" = 1 ]; then return 0; fi
            if has_logdoc_target "$@"; then return 1; fi
            return 0
            ;;
        *)
            is_symbol_form "$_pat" && return 0
            return 1 ;;
    esac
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

# rg driven retrieval: judge the pattern (see header). A bare identifier is
# symbol location and must go through ast-grep / serena instead.
if [ "$first" = "rg" ]; then
    shift
    if rg_pattern_is_symbol "$@"; then
        echo "rg 的 pattern 是裸标识符——这是符号定位。符号定位用 ast-grep（结构）/ serena（引用与关系，MCP）；字符串字面量（配置键、日志文本、文档）用 rg -F \"<字面量>\" 并在汇报写理由。规则见 AGENTS.md「代码检索与分析」。" >&2
        exit 2
    fi
    exit 0
fi
exit 0
