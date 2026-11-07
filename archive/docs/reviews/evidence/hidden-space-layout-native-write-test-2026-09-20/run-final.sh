#!/usr/bin/env bash
# FINAL minimal owned-WID hidden-Space native write test.
# Owned fixture only. No Spool layout mutation. Native Space readback only.
# Usage: run-final.sh <pid> <wid> <outfile>
set -u
PID="$1"; WID="$2"; OUT="$3"
GATE=/tmp/spool-hidden-probe-fixture/GATE
CLI=/Users/W/.orca/workspaces/spool/cowfish/target/debug/spool
DIR=/Users/W/.orca/workspaces/spool/cowfish/docs/reviews/evidence/hidden-space-layout-native-write-test-2026-09-20
PROBE="$DIR/hiddenwid"

rm -f "$GATE"; : > "$OUT"
log() { printf '\n===== %s | %s =====\n' "$(date -u +%Y-%m-%dT%H:%M:%SZ)" "$1" >> "$OUT"; }

log "1. native Space state BEFORE (independent readback)"
"$CLI" space list --source native >> "$OUT" 2>&1

log "2. probe starts: binds AX element to exact WID while source Space VISIBLE"
"$PROBE" "$PID" "$WID" "$GATE" 420 180 560 400 >> "$OUT" 2>&1 &
PROBE_JOB=$!
for _ in $(seq 1 300); do grep -q '"phase":"baseline_visible"' "$OUT" && break; sleep 0.1; done

log "3. switching Space 1 -> 736 (source Space 1 leaves visibility)"
"$CLI" space focus 736 --json >> "$OUT" 2>&1
sleep 2.5

log "4. native Space state with source INVISIBLE"
"$CLI" space list --source native >> "$OUT" 2>&1

log "5. opening gate -> probe writes while target is on the INVISIBLE Space"
sleep 1.0
touch "$GATE"
wait $PROBE_JOB
log "6. probe finished"

log "7. native Space state, still away from source"
"$CLI" space list --source native >> "$OUT" 2>&1

log "8. returning to Space 1"
"$CLI" space focus 1 --json >> "$OUT" 2>&1
sleep 2.5

log "9. native Space state AFTER return"
"$CLI" space list --source native >> "$OUT" 2>&1

log "10. independent AX/CG readback after return (no write: gate pre-opened, geometry unchanged)"
touch "$GATE"
timeout 8 "$PROBE" "$PID" "$WID" "$GATE" 420 180 560 400 >> "$OUT" 2>&1

log "DONE"
