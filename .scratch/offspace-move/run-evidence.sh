#!/bin/zsh
# One-shot evidence run for the off-Space window move research.
# Target: a self-created NSWindow helper (pid 72075, wid 194731).
set -u
cd "$(dirname "$0")"
OUT=evidence
PROBE=/tmp/offspace-move/probe
WORKER=/Users/W/.orca/workspaces/spool/rm-verify/.build/product/spool
PID=72075
WID=194731

{
  echo "date: $(date '+%Y-%m-%d %H:%M:%S %Z')"
  echo "sw_vers:"; sw_vers
  echo "daemon:"; pgrep -fl "spool run" || echo "none"
  echo "spaces:"; $PROBE spaces
  echo "helper state:"; cat /tmp/offspace-move/helper-state.json
} > $OUT/00-environment.txt

# 1. Baseline: target window on non-current Space #3987.
$PROBE move-space 3987 $WID > $OUT/01-move-to-3987.txt
sleep 0.5
{
  echo "== spaces =="; $PROBE spaces
  echo "== frame =="; $PROBE frame $WID
  echo "== ax (AXWindows vs AXFocusedWindow) =="; $PROBE ax $PID
  echo "== remote facts =="; $PROBE remote-facts $PID $WID
} > $OUT/02-offspace-baseline.txt

# 2. Remote token write while off-Space.
$PROBE remote-write $PID $WID 320 240 760 460 > $OUT/03-remote-token-write.txt

# 3. Cached AX element: capture from AXWindows on the current Space, then move away, then write.
$PROBE move-space 1 $WID > /dev/null; sleep 0.4
$PROBE cached-write $PID $WID 3987 480 280 700 420 > $OUT/04-cached-element-write.txt

# 4. AXFocusedWindow acquisition while off-Space, then write.
$PROBE locate-write $PID $WID 3987 220 360 640 400 > $OUT/05-focused-window-write.txt

# 5. Candidate 3: move in, AX write, dwell, move back.
$PROBE round-trip $PID $WID 3987 1 600 320 680 440 800 > $OUT/06-round-trip-success.txt

# 6. Candidate 3 failure: interrupt after move-in + write (no move-back).
$PROBE round-trip $PID $WID 3987 1 520 280 700 420 300 interrupt > $OUT/07-round-trip-interrupt.txt
{ echo "== state after interrupt =="; $PROBE frame $WID; } >> $OUT/07-round-trip-interrupt.txt
# recover: put it back on its home Space
$PROBE move-space 3987 $WID > /dev/null; sleep 0.4
{ echo "== state after manual recovery =="; $PROBE frame $WID; } >> $OUT/07-round-trip-interrupt.txt

# 7. SLS private move/transform on an off-Space window.
{ $PROBE sls-move $WID 500 500; $PROBE sls-transform $WID 80 40; $PROBE frame $WID; } > $OUT/08-sls-move-transform-offspace.txt

# 8. Same SLS calls on a current-Space window (control).
$PROBE move-space 1 $WID > /dev/null; sleep 0.4
{ echo "== on current Space =="; $PROBE sls-move $WID 500 500; $PROBE sls-transform $WID 80 40; $PROBE frame $WID; } > $OUT/09-sls-move-transform-onspace.txt
$PROBE move-space 3987 $WID > /dev/null; sleep 0.4

# 9. Legacy SLSMoveWindowsToManagedSpace.
{ /tmp/offspace-move/legacymove $WID 1; $PROBE frame $WID; } > $OUT/10-legacy-move.txt
$PROBE move-space 3987 $WID > /dev/null; sleep 0.4

# 10. AppleScript / System Events, off-Space then on current Space.
{
  echo "== off-Space (window on 3987, current 1) =="
  perl -e 'alarm 15; exec @ARGV' osascript -e 'tell application "System Events" to tell first process whose unix id is 72075 to get {count of windows, name of windows}' 2>&1
  perl -e 'alarm 15; exec @ARGV' osascript -e 'tell application "System Events" to tell first process whose unix id is 72075 to get position of window 1' 2>&1
} > $OUT/11-applescript-offspace.txt
$PROBE move-space 1 $WID > /dev/null; sleep 0.4
{
  echo "== on current Space =="
  perl -e 'alarm 15; exec @ARGV' osascript -e 'tell application "System Events" to tell first process whose unix id is 72075 to set position of window 1 to {333, 244}' 2>&1
  $PROBE frame $WID
} > $OUT/12-applescript-onspace.txt
$PROBE move-space 3987 $WID > /dev/null; sleep 0.4

# 11. CGSSetWindowTransform on an off-Space window.
{ /tmp/offspace-move/cgstransform $WID; $PROBE frame $WID; } > $OUT/13-cgs-transform.txt

# 12. Symbol inventory.
$PROBE sls-symbols > $OUT/14-symbols.txt

echo "evidence written to $PWD/$OUT"
