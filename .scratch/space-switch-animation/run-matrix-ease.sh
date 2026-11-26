#!/bin/zsh
# prototype: full matrix with easeInOut progress curve (smooth interpolation).
set -u
TOOL=/tmp/space-switch-animation/space_gesture_proto
DIR=/Users/W/.orca/workspaces/spool/proto-108-space-anim/.scratch/space-switch-animation
EVID="$DIR/evidence"
LOG="$DIR/matrix-ease.log"
: > "$LOG"
run_case() {
  local T=$1 delta=$2 curve=$3 label=$4
  echo "=== $label T=$T delta=$delta curve=$curve ===" | tee -a "$LOG"
  "$TOOL" "$T" "$delta" auto "$EVID/$label.json" "$curve" "$label" 2>&1 | tee -a "$LOG" | grep -E '^(posted|switched=|wrote)'
  sleep 1
}
# Start from index 1 (6627); +1/-1 pairs
for T in 120 250 400; do
  run_case "$T"  1 easeInOut "ease-t$T-d1"
  run_case "$T" -1 easeInOut "ease-t${T}-dm1"
done
# delta=2 from index 0 -> 2 and back
/tmp/space-lab/space_lab27 -1 >/dev/null 2>&1
sleep 1
for T in 120 250 400; do
  run_case "$T"  2 easeInOut "ease-t$T-d2"
  run_case "$T" -2 easeInOut "ease-t${T}-dm2"
done
echo "MATRIX DONE" | tee -a "$LOG"
