#!/bin/sh
set -eu

probe_dir=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
repo_dir=$(CDPATH= cd -- "$probe_dir/../../.." && pwd)
build_dir="$repo_dir/target/order-out-probe"
evidence_dir="$probe_dir/evidence"
mkdir -p "$build_dir" "$evidence_dir"

state_path="$evidence_dir/app-state.json"
events_path="$evidence_dir/window-events.jsonl"
evidence_path="$evidence_dir/evidence.json"
summary_path="$evidence_dir/summary.json"
app_log="$evidence_dir/app.log"
service_pid="${SERVICE_PID:-93965}"

if pgrep -f '[.]/target/debug/spool service run' >/dev/null 2>&1; then
    printf '%s\n' 'ERROR: direct Spool service is running. Stop its direct PID with SIGTERM before this probe.' >&2
    exit 69
fi

xcrun clang -fobjc-arc -fblocks -Wall -Wextra -Werror \
    -framework Cocoa -framework ApplicationServices \
    "$probe_dir/order_out_probe_app.m" -o "$build_dir/order_out_probe_app"
xcrun clang -fobjc-arc -fblocks -Wall -Wextra -Werror \
    -framework Cocoa -framework ApplicationServices \
    "$probe_dir/order_out_probe_controller.m" -o "$build_dir/order_out_probe_controller"

: >"$state_path"
: >"$events_path"
: >"$app_log"
csrutil status >"$evidence_dir/sip-status.txt" 2>&1 || true
xcrun dyld_info -exports /System/Library/PrivateFrameworks/SkyLight.framework/SkyLight 2>/dev/null | \
    grep -E 'SLS(MainConnectionID|OrderWindow|GetWindowBounds)' >"$evidence_dir/skylight-exports.txt" || true
{
    printf 'timestamp=%s\n' "$(date -u '+%Y-%m-%dT%H:%M:%SZ')"
    sw_vers
    uname -a
    xcode-select -p
    clang --version | head -2
    printf 'direct_service_pids='
    pgrep -f '[.]/target/debug/spool service run' || true
    printf '\n'
} >"$evidence_dir/environment.txt" 2>&1

"$build_dir/order_out_probe_app" --state-path "$state_path" --events-path "$events_path" >"$app_log" 2>&1 &
app_pid=$!

cleanup() {
    if kill -0 "$app_pid" 2>/dev/null; then
        kill -TERM "$app_pid" 2>/dev/null || true
        for _ in 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20; do
            kill -0 "$app_pid" 2>/dev/null || break
            sleep 0.1
        done
        if kill -0 "$app_pid" 2>/dev/null; then kill -KILL "$app_pid" 2>/dev/null || true; fi
    fi
    wait "$app_pid" 2>/dev/null || true
}
trap cleanup EXIT INT TERM

for _ in 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 22 23 24 25 26 27 28 29 30 31 32 33 34 35 36 37 38 39 40 41 42 43 44 45 46 47 48 49 50; do
    [ -s "$state_path" ] && break
    kill -0 "$app_pid" 2>/dev/null || break
    sleep 0.1
done
if [ ! -s "$state_path" ] || ! kill -0 "$app_pid" 2>/dev/null; then
    printf '%s\n' 'ERROR: target App failed to publish initial state.' >&2
    cat "$app_log" >&2 || true
    exit 1
fi

set +e
"$build_dir/order_out_probe_controller" \
    --pid "$app_pid" \
    --state "$state_path" \
    --events "$events_path" \
    --evidence "$evidence_path"
controller_rc=$?
set -e

cleanup
trap - EXIT INT TERM
{
    printf 'service_pid_expected=%s\n' "$service_pid"
    ps -p "$service_pid" -o pid=,ppid=,stat=,etime=,command= || true
    printf 'direct_service_pids='
    pgrep -f '[.]/target/debug/spool service run' || true
    printf '\nprobe_app_pids='
    pgrep -f 'order_out_probe_app' || true
    printf '\n'
} >"$evidence_dir/process-state-after.txt" 2>&1

python3 - "$evidence_path" "$summary_path" "$evidence_dir/sip-status.txt" <<'PY_SUMMARY'
import json, sys
evidence_path, summary_path, sip_path = sys.argv[1:4]
with open(evidence_path) as f:
    d = json.load(f)
rounds = []
for r in d.get("rounds", []):
    before = r["before"]["windows"]
    after = r["afterOrderOut"]["windows"]
    restored = r["afterRestore"]["windows"]
    rounds.append({
        "round": r["round"],
        "pass": r["pass"],
        "targetBefore": before[1]["appKit"],
        "targetAfterOrderOut": after[1]["appKit"],
        "targetOnScreenBefore": before[1]["cg"]["onScreen"],
        "targetOnScreenAfterOrderOut": after[1]["cg"]["onScreen"],
        "targetOnScreenAfterRestore": restored[1]["cg"]["onScreen"],
        "orderOutResult": r["orderOutCall"]["result"],
        "restoreCalls": [{"mode": c["mode"], "relativeTo": c["relativeTo"], "result": c["result"]} for c in r["restoreCalls"]],
        "clickWhileOrderedOutReceivedMouseDown": r["clickAtOriginalPositionWhileOrderedOut"]["receivedMouseDown"],
        "restoreSameWindowNumber": r["checks"]["restoreSameID"],
        "restoreSameFrame": r["checks"]["restoreSameFrame"],
        "otherWindowsStayedOnScreen": r["checks"]["otherWindowsStayedOnScreen"],
        "appAlive": r["checks"]["appAlive"],
    })
k = d.get("keyWindowBoundary", {})
cal = d.get("orderModeCalibration", {})
summary = {
    "schema": "spool.order-out-probe.summary.v1",
    "verdict": d.get("verdict"),
    "failureReasons": d.get("failureReasons", []),
    "host": {
        "osVersion": d.get("environment", {}).get("osVersion"),
        "sip": open(sip_path).read().strip(),
        "tcc": d.get("environment", {}).get("tcc"),
    },
    "api": d.get("environment", {}).get("symbols"),
    "ownWindowModeCalibration": {
        "calls": [{"mode": c["mode"], "relativeTo": c["relativeTo"], "result": c["result"], "label": c["label"]} for c in cal.get("calls", [])],
        "afterMode0OnScreen": cal.get("observations", {}).get("afterMode0", {}).get("onScreen"),
        "afterMode1OnScreen": cal.get("observations", {}).get("afterMode1", {}).get("onScreen"),
        "afterMode2OnScreen": cal.get("observations", {}).get("afterMode2", {}).get("onScreen"),
        "afterInvalidMode3Result": next((c["result"] for c in cal.get("calls", []) if c["mode"] == 3), None),
    },
    "foreignWindowRounds": rounds,
    "keyWindowBoundary": {
        "orderOutResult": k.get("orderOutCall", {}).get("result"),
        "restoreCalls": [{"mode": c["mode"], "relativeTo": c["relativeTo"], "result": c["result"]} for c in k.get("restoreCalls", [])],
        "checks": k.get("checks"),
        "appAlive": k.get("afterRestore", {}).get("processAlive"),
    },
    "realStandardAppTest": d.get("realAppTest"),
    "evidenceFile": "evidence.json",
}
with open(summary_path, "w") as f:
    json.dump(summary, f, indent=2, sort_keys=True)
    f.write("\n")
PY_SUMMARY

printf 'controller_exit=%d\n' "$controller_rc" >>"$evidence_dir/environment.txt"
printf '%s\n' "evidence=$evidence_path" "summary=$summary_path" "state=$state_path" "events=$events_path" "app_log=$app_log"
exit "$controller_rc"
