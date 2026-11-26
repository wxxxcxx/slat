#!/bin/zsh
# prototype: drive the one-off gesture stretcher through the T x delta matrix.
# Each case records an evidence JSON under .scratch/space-switch-animation/evidence/.
# Requires 3 normal-enough Spaces; starts from index 1, returns after each pair.
set -u
TOOL=/tmp/space-switch-animation/space_gesture_proto
DIR=/Users/W/.orca/workspaces/spool/proto-108-space-anim/.scratch/space-switch-animation
mkdir -p "$DIR/evidence"
LOG="$DIR/matrix.log"
: > "$LOG"
run_case() {
  local T=$1 delta=$2 curve=$3 label=$4
  local out="$DIR/evidence/$label.json"
  echo "=== $label T=$T delta=$delta curve=$curve ===" | tee -a "$LOG"
  "$TOOL" "$T" "$delta" auto "$out" "$curve" "$label" 2>&1 | tee -a "$LOG"
  echo "" | tee -a "$LOG"
  sleep 1
}
# Baseline T=0, delta=+1 and -1 (from index 1 to 2 and back).
run_case 0  1 flat baseline-t0-d1
run_case 0 -1 flat baseline-t0-dm1
# Stretched: +1/-1 pairs from index 1.
for T in 120 250 400; do
  run_case "$T"  1 flat "t$T-d1"
  run_case "$T" -1 flat "t${T}-dm1"
done
# delta=+2 from index 0 -> 2, then -2 back. Move to index 0 first.
/tmp/space-lab/space_lab27 -1 >/dev/null 2>&1
sleep 1
for T in 0 120 250 400; do
  run_case "$T"  2 flat "t$T-d2"
  run_case "$T" -2 flat "t${T}-dm2"
done
echo "MATRIX DONE" | tee -a "$LOG"
