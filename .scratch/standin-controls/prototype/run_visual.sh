#!/bin/bash
# Run the visual half of the stand-in controls prototype and capture its window
# through the window server so the composited blur material is visible.
set -uo pipefail
DIR=".scratch/standin-controls/prototype"
LOG="$DIR/visual.log"
PNG="$DIR/window.png"
rm -f "$LOG" "$PNG"
swift "$DIR/standin_controls_probe.swift" --visual >"$LOG" 2>&1 &
PID=$!
NUM=""
for _ in $(seq 1 300); do
  NUM=$(sed -n 's/.*windowNumber=\([0-9][0-9]*\).*/\1/p' "$LOG" | head -1)
  [ -n "$NUM" ] && break
  sleep 0.1
done
if [ -z "$NUM" ]; then
  echo "runner: no window number appeared" >&2
  cat "$LOG" >&2
  kill "$PID" 2>/dev/null || true
  exit 1
fi
sleep 1.5
screencapture -x -l "$NUM" "$PNG"
echo "runner: captured window $NUM -> $PNG (exit $?)"
wait "$PID"
echo "runner: probe exited"
