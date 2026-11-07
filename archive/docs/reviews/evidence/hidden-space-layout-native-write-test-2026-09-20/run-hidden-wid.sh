#!/usr/bin/env bash
# Minimal owned-WID hidden-Space native write test.
# Usage: run-hidden-wid.sh <pid> <wid> <outfile>
# Owned fixture only. Never touches user windows.
set -u
PID="$1"; WID="$2"; OUT="$3"
GATE=/tmp/spool-hidden-probe-fixture/GATE
CLI=/Users/W/.orca/workspaces/spool/cowfish/target/debug/spool
PROBE=/Users/W/.orca/workspaces/spool/cowfish/docs/reviews/evidence/hidden-space-layout-native-write-test-2026-09-20/hiddenwid

rm -f "$GATE"; : > "$OUT"
log() { printf '\n===== %s | %s =====\n' "$(date -u +%Y-%m-%dT%H:%M:%SZ)" "$1" >> "$OUT"; }

log "0. space topology before"
"$CLI" space list >> "$OUT" 2>&1

log "1. starting probe: binds AX element to WID while source Space VISIBLE"
"$PROBE" "$PID" "$WID" "$GATE" ${4:-300} ${5:-200} ${6:-700} ${7:-500} >> "$OUT" 2>&1 &
PROBE_JOB=$!

for _ in $(seq 1 200); do grep -q '"phase":"baseline_visible"' "$OUT" && break; sleep 0.1; done

log "2. switching Space 1 -> 736 (source Space 1 becomes invisible)"
"$CLI" space focus 736 --json >> "$OUT" 2>&1
sleep 2.0

log "3. space topology with source INVISIBLE"
"$CLI" space list >> "$OUT" 2>&1

log "4. opening gate -> probe writes while target is HIDDEN"
sleep 1.0
touch "$GATE"

wait $PROBE_JOB
log "5. probe finished"

log "6. still away: source Space not yet re-shown"
"$CLI" space list >> "$OUT" 2>&1

log "7. returning to Space 1"
"$CLI" space focus 1 --json >> "$OUT" 2>&1
sleep 2.0

log "8. space topology after return"
"$CLI" space list >> "$OUT" 2>&1

log "9. spool view of fixture after return"
"$CLI" window list --json 2>/dev/null | python3 -c "
import sys,json
try:
  rows=json.load(sys.stdin)
except Exception as e:
  print('parse-error',e); sys.exit()
print(json.dumps([r for r in rows if r.get('pid')==$PID],indent=2))
" >> "$OUT" 2>&1

log "DONE"
