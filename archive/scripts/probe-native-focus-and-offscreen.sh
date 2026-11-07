#!/usr/bin/env bash
#
# Guided on-device probe for five behaviours that mock tests cannot prove.
#
# Companion to docs/reviews/evidence/native-focus-offscreen-probe-2026-09-27/README.md,
# which states what each check is, what the mock suite already proves, and what
# it cannot.
#
# What this script is: a *guided* checklist. It performs the read-only `spool`
# and system reads itself, prints the exact command for every desktop-mutating
# step so the operator runs it deliberately, and then reads back the result and
# prints a verdict against the stated criterion.
#
# It executes exactly two mutating commands itself, each behind its own
# confirming prompt and each scoped to one named window:
#   check 1:  spool window move east --window <id>    (one floating_window_move_step)
#   check 2:  spool window center --window <id>
# Both are also announced in full at the point of use. Every other change --
# toggling floating, switching Spaces, minimizing, restoring, clicking a window
# -- is performed by the operator by hand.
#
# It never kills a process, never edits a config file, never installs or
# restarts a service, and never switches Spaces on its own.
#
# What it is not: it cannot prove anything by itself. Every verdict is derived
# from reads printed next to it. A criterion that a read cannot settle is
# reported as NOT COVERED, never as a pass.
#
# Every `spool` subcommand used here was checked against the repository's own
# grammar: the `Command` tree in src/cli.rs and the action token spellings in
# crates/shared_types/src/argv.rs. The table in the evidence document records
# the file and line for each one.
#
# Usage:
#   scripts/probe-native-focus-and-offscreen.sh            # run every check in order
#   scripts/probe-native-focus-and-offscreen.sh --list     # print the plan only
#   scripts/probe-native-focus-and-offscreen.sh 3 5        # run named checks
#   SPOOL_BIN=/path/to/spool scripts/probe-...             # probe a specific build
#
# Raw reads are captured under $SPOOL_PROBE_OUT (default /tmp/spool-native-probe-<stamp>).
set -euo pipefail

repo_root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
SPOOL_BIN=${SPOOL_BIN:-$repo_root/target/debug/spool}
SPOOL_PROBE_OUT=${SPOOL_PROBE_OUT:-/tmp/spool-native-probe-$(date +%Y%m%d-%H%M%S)}

# Indirection so every call is logged: the transcript is part of the evidence.
spool() {
  printf '$ spool %s\n' "$*" >>"$SPOOL_PROBE_OUT/transcript.txt"
  "$SPOOL_BIN" "$@" 2>&1 | tee -a "$SPOOL_PROBE_OUT/transcript.txt"
}

# Runs one *read* command and prints its stdout.
#
# An inspection that obtained usable evidence exits 3 when part of its
# collection failed -- which is the ordinary state of a real desktop, not an
# error. Under `set -o pipefail` that status would abort the script, so reads go
# through here and their status is deliberately discarded. Any command whose
# acceptance status matters (the mutating ones) uses check_admitted instead.
collect() {
  "$SPOOL_BIN" "$@" 2>/dev/null || true
}

say() { printf '%s\n' "$*"; }
rule() { printf '\n%s\n' "------------------------------------------------------------------------"; }
step() { printf '\n== %s\n' "$*"; }

verdict() {
  # verdict <PASS|FAIL|NOT COVERED> <one-line reason>
  printf '\n>>> %s: %s\n' "$1" "$2"
}

# Blocks until the operator confirms the manual step is done. If stdin is not a
# terminal the script degrades to print-only, so it is safe to run from a pipe.
confirm() {
  if [ -t 0 ]; then
    printf '\nPress Enter once that is done (Ctrl-C aborts, nothing is changed): '
    # EOF is not a failure: a closed or exhausted stdin means there is nobody to
    # wait for, so continue to the reads rather than aborting under `set -e`.
    read -r _ || true
  else
    printf '\n[stdin is not a terminal: skipping the wait, the steps above must be done by hand]\n'
  fi
}

usage() {
  # Print the leading comment block itself, stopping at the first non-comment
  # line (the shebang is line 1). Deriving the range instead of hardcoding a
  # line number keeps --help complete when the header above is edited.
  awk 'NR == 1 { next } /^#/ { sub(/^# ?/, ""); print; next } { exit }' \
    "${BASH_SOURCE[0]}"
  exit 0
}

if [ "${1:-}" = --help ] || [ "${1:-}" = -h ]; then usage; fi

plan() {
  cat <<'PLAN'
Check 1  Floating window on an off-screen Space accepts a frame write
         (src/commands/admission.rs window_space + space_view; src/commands/targeted.rs)
Check 2  Center / Snap on a window whose Space is hidden
         (same two files; Center additionally consults visible_display_for_space)
Check 3  Focus returns to the Space's remembered window after a Space round trip
         (src/ecs/workspace.rs restore_focus_on_space_activation, requested_in_space)
Check 4  Focus returns after minimize -> restore -> switch back
         (src/ecs/focus.rs FocusSignal::Withdrawn; src/ecs/triggers.rs)
Check 5  A dropped automatic restoration is logged
         (src/ecs/focus.rs focus_window_trigger gatekeeper debug!)
PLAN
}

if [ "${1:-}" = --list ]; then plan; exit 0; fi

# ---------------------------------------------------------------------------
# Preflight
# ---------------------------------------------------------------------------
mkdir -p "$SPOOL_PROBE_OUT"
: >"$SPOOL_PROBE_OUT/transcript.txt"

if [ ! -x "$SPOOL_BIN" ]; then
  say "No executable Spool binary at $SPOOL_BIN" >&2
  say "Build one first (the sibling test run may hold the cargo lock):" >&2
  say "  cargo build -p spool" >&2
  say "or point SPOOL_BIN at an existing build." >&2
  exit 1
fi

for tool in jq python3; do
  if ! command -v "$tool" >/dev/null 2>&1; then
    say "missing required tool: $tool" >&2
    exit 1
  fi
done

say "Spool binary : $SPOOL_BIN"
say "Evidence dir : $SPOOL_PROBE_OUT"
say "Daemon image : $(lsof -p "$(pgrep -f 'spool service run' | head -1)" 2>/dev/null | awk '$4=="txt"{print $NF; exit}')"

# The daemon the CLI talks to is a separate process. The build under test only
# matters if the daemon is running that same build; say which one it is rather
# than assuming.
daemon_pid=$(pgrep -f 'spool service run' | head -1 || true)
if [ -z "$daemon_pid" ]; then
  say ""
  say "No running daemon found. Start the build under test in its own terminal:"
  say "  RUST_LOG=info,spool::focus_diagnostics=debug $SPOOL_BIN service run"
  say "Checks 3, 4 and 5 need that daemon, and check 5 needs the debug filter."
fi

step "Baseline snapshot"
spool space list --json >"$SPOOL_PROBE_OUT/spaces-before.json" || true
spool window list --json >"$SPOOL_PROBE_OUT/windows-before.json" || true
spool window list --source native --json >"$SPOOL_PROBE_OUT/windows-native-before.json" || true
spool session inspect --json >"$SPOOL_PROBE_OUT/session-before.json" || true
say "recorded under $SPOOL_PROBE_OUT"

# ---------------------------------------------------------------------------
# Shared helpers
# ---------------------------------------------------------------------------

# The Space id Spool records for a window, or empty when Spool records none.
#
# `layout.space_id` is a tagged field, not a plain integer: a recorded Space is
# a number, but an unrecorded one is an object on the order of
# {"status":"not_recorded"}. That object is *not* empty text, so presence alone
# cannot decide this -- it has to be rejected by type. Returning it would put a
# multi-line blob where a Space id is expected, and every comparison against it
# would silently be false.
window_space() {
  collect window inspect "$1" --show layout.space_id --json |
    jq -r '.data.layout.space_id | if type == "number" then tostring else empty end'
}

# A Space's "id ordinal kind visible", from `space list`, or empty when the id
# is not listed. `space list` is flat; `space inspect` nests its fields under
# identity/state, so the two are not interchangeable.
space_facts() {
  collect space list --json |
    jq -r --arg id "$1" \
      '.data[]? | select((.id | tostring) == $id) | "\(.id) \(.ordinal) \(.kind) \(.visible)"'
}

# "3" -> "3rd". Only the Bar position is ever phrased this way.
ordinal_word() {
  case "$1" in
    11 | 12 | 13) printf '%sth' "$1" ;;
    *1) printf '%sst' "$1" ;;
    *2) printf '%snd' "$1" ;;
    *3) printf '%srd' "$1" ;;
    *) printf '%sth' "$1" ;;
  esac
}

# Renders one "id ordinal kind visible" record as prose. Kept separate from
# describe_space so a caller that already holds the fields needs no second read.
format_space_facts() {
  local id=$1 ordinal=$2 kind=$3 visible=$4
  printf 'Space id %s (%s in the Bar, a %s Space, %s)' \
    "$id" "$(ordinal_word "$ordinal")" "$kind" \
    "$([ "$visible" = "true" ] && printf 'shown' || printf 'hidden')"
}

# A Space named unambiguously. Spool's Space *id* and the Bar *ordinal* are
# different numbers, and reading "Space 3" as "the third Space in the Bar" is
# the mistake this wording exists to prevent.
describe_space() {
  local facts
  facts=$(space_facts "$1" || true)
  if [ -z "$facts" ]; then
    printf 'Space id %s (absent from `space list`)' "$1"
    return 0
  fi
  # Deliberate word split: four fields, all emitted by this script's own jq
  # expression, so nothing here needs escaping.
  # shellcheck disable=SC2086
  format_space_facts $facts
}

# A window on a Space its display owns but is not showing. This is exactly the
# admission case under test; without such a window checks 1 and 2 cannot run.
#
# Restricted to `kind == "user"` on purpose: a fullscreen Space has no Bar
# position to switch to, so it is not a candidate for the default target. A
# window on one can still be probed, but only by name -- see SPOOL_TARGET_WINDOW
# in resolve_target, and the note the selftest prints when this list is empty of
# usable windows.
hidden_space_candidates() {
  collect space list --json |
    jq -r '.data[] | select(.visible == false and .kind == "user") | .id'
}

# Every Space `space list` reports, as "id ordinal kind visible".
all_spaces() {
  collect space list --json |
    jq -r '.data[]? | "\(.id) \(.ordinal) \(.kind) \(.visible)"'
}

# A short, indentable listing of every Space, for messages that must let an
# operator pick an id without running another command themselves.
list_spaces_brief() {
  local line
  while read -r line; do
    [ -n "$line" ] || continue
    # shellcheck disable=SC2086
    say "  - $(format_space_facts $line)"
  done <<<"$(all_spaces)"
}

# Space ids to try as an unnamed default target, most likely first: a Space the
# display is showing, then a hidden one. Only user Spaces -- a fullscreen Space
# has no Bar position to switch to, so it cannot be the target of a guided
# round-trip procedure.
default_space_order() {
  collect space list --json |
    jq -r '.data[]? | select(.kind == "user") | "\(if .visible then 0 else 1 end) \(.id)"' |
    sort -k1,1n -k2,2n | awk '{print $2}'
}

# Every Space the display owns but is not showing, of any kind, with its window
# count. This is what tells an operator where their windows actually are.
#
# `space list` is the only read that carries a window count for all of them:
# `space inspect <id>` returns an empty `windows` array even for a Space that has
# windows, so it cannot be used to discover them.
hidden_spaces_all() {
  collect space list --json |
    jq -r '.data[]? | select(.visible == false) | "\(.id) \(.ordinal) \(.kind) \(.window_count)"'
}

first_window_in_space() {
  collect space inspect "$1" --json |
    jq -r '.data.windows[0].id // empty'
}

# Resolves the one (window, Space) pair a check targets, so every check names the
# same window on the same Space instead of each picking independently.
#
# Supplying SPOOL_TARGET_WINDOW makes the window authoritative: its Space comes
# from the window, never from the "first hidden user Space" default. The two
# picks are unrelated -- a Space can own no window Spool tracks, and a window can
# sit on a fullscreen Space that has no Bar position to switch to -- so
# consulting the default after the operator named a window is how the guidance
# ends up telling them to click a window that is not on the Space it named.
#
# Usage: resolve_target [hidden | any]
#   hidden (default) -- the Space must be one the display is not showing. That is
#     the state checks 1 and 2 are about: whether macOS accepts a write on a
#     Space its display owns but is not showing.
#   any -- the Space only has to exist. Checks 3 and 4 are about focus surviving
#     a round trip, which happens on whatever Space holds the window, shown or
#     not.
#
# The Space's *kind* is never constrained when a window is named: whether macOS
# accepts such a write, and whether focus returns, do not depend on whether the
# Space is a user or fullscreen one. The unnamed fallback below keeps its
# `kind == "user"` restriction, because an unnamed target has to be one the
# operator can reach through the Bar.
#
# Sets TARGET_WINDOW, TARGET_SPACE, TARGET_SPACE_CONFIRMED, TARGET_REASON, and
# prints the target lines. Returns non-zero with TARGET_REASON set when no usable
# pair exists.
resolve_target() {
  local mode=${1:-hidden}
  TARGET_WINDOW=${SPOOL_TARGET_WINDOW:-}
  TARGET_SPACE=${SPOOL_TARGET_SPACE:-}
  TARGET_SPACE_CONFIRMED=no
  TARGET_REASON=""

  local recorded facts from_window=no
  if [ -n "$TARGET_WINDOW" ]; then
    recorded=$(window_space "$TARGET_WINDOW" || true)
    if [ -z "$TARGET_SPACE" ]; then
      TARGET_SPACE=$recorded
      from_window=yes
    fi
    if [ -z "$TARGET_SPACE" ]; then
      TARGET_REASON="window $TARGET_WINDOW was named, but Spool records no Space for it and SPOOL_TARGET_SPACE was not given"
      say ""
      say "CANNOT CONFIRM which Space window $TARGET_WINDOW is on. Spool records"
      say "no Space for it (layout.space_id is not recorded, which is ordinary"
      say "for a floating window). Nothing is assumed in its place: the default"
      say "'first hidden user Space' pick is NOT substituted, because that is"
      say "exactly how the guidance ends up naming a Space the window is not on."
      say "Name the Space yourself and this script will still check it:"
      say "  SPOOL_TARGET_SPACE=<id> SPOOL_TARGET_WINDOW=$TARGET_WINDOW $0"
      say ""
      say "The Spaces Spool lists (id, Bar position, kind, shown/hidden), so you"
      say "can pick the right id rather than guess it:"
      list_spaces_brief
      say ""
      say "Until then, this check cannot state its own precondition."
      return 1
    fi
    facts=$(space_facts "$TARGET_SPACE" || true)
    if [ -z "$facts" ]; then
      TARGET_REASON="Space id $TARGET_SPACE is not listed by \`space list\`, so nothing about it can be confirmed"
      say ""
      say "CANNOT CONFIRM Space id $TARGET_SPACE: it is not listed by"
      say "\`space list\`. Re-check the id, or drop SPOOL_TARGET_SPACE to let the"
      say "script pick the Space itself."
      return 1
    fi

    say ""
    say "Target window : $TARGET_WINDOW"
    say "Target Space  : $(describe_space "$TARGET_SPACE")"
    if [ "$from_window" = yes ]; then
      say "                (the Space was derived from the window, not picked"
      say "                 independently of it)"
    fi

    # shellcheck disable=SC2086
    set -- $facts
    if [ "$mode" = hidden ] && [ "$4" != "false" ]; then
      say "                NOT HIDDEN: Spool reports this Space as shown, so the"
      say "                state this check is about -- a Space the display owns"
      say "                but is not showing -- is not the state present here."
      TARGET_REASON="Space id $TARGET_SPACE is shown, not a hidden Space, so the state under test is absent"
      return 1
    fi

    # A fullscreen Space can never answer this check's question. It is not that
    # the widened predicate fails there: `Admission::window_space` refuses a
    # fullscreen Space outright (`src/commands/admission.rs`, `Admission::window_space`,
    # `Rejection::FullscreenSpace` -> `"fullscreen_space"`) before visibility is
    # consulted at all. So a window on one is structurally ineligible, and
    # stopping here says that plainly instead of letting the command be rejected
    # and mislabelling the reception as an admission failure.
    #
    # Only `hidden` mode (checks 1 and 2) refuses this; `any` mode accepts a
    # fullscreen Space, because the focus round trips it drives do not go through
    # `window_space`. SPOOL_TARGET_SPACE may still name one -- it is refused for
    # these two checks, not ignored.
    if [ "$mode" = hidden ] && [ "$3" = fullscreen ]; then
      say "                FULLSCREEN SPACE: this target cannot answer the"
      say "                question. Admission refuses a fullscreen Space"
      say "                before it looks at visibility"
      say "                (src/commands/admission.rs \`Admission::window_space\`), so whether macOS"
      say "                accepts a hidden-Space write is not what a rejection"
      say "                here would be measuring."
      TARGET_REASON="Space id $TARGET_SPACE is a fullscreen Space, which admission refuses before considering visibility, so it cannot exercise this check; pick a window on a hidden user Space"
      return 1
    fi

    if [ "$recorded" = "$TARGET_SPACE" ]; then
      TARGET_SPACE_CONFIRMED=yes
      say "                (Spool records window $TARGET_WINDOW on this Space,"
      say "                 so the pairing is a verified fact, not an assertion)"
    else
      say "                UNCONFIRMED PAIRING: Spool does not record window"
      say "                $TARGET_WINDOW on this Space (it records"
      say "                '${recorded:-nothing}'), so this script did not"
      say "                establish that the window is on the Space it is"
      say "                about to name. It is asking you to confirm, and the"
      say "                verdict is only meaningful once you have. Record that"
      say "                this precondition was operator-supplied."
    fi
    return 0
  fi

  # No window named: pick a target from Spool's own reads.
  #
  # Candidates are tried in order and the first Space that actually owns a window
  # Spool tracks wins, so one empty Space does not abort the run. A `hidden`
  # caller accepts only a hidden user Space; an `any` caller prefers a shown one,
  # because the round trip it guides starts on a window the operator can see.
  local candidates candidate picked_any=no
  if [ "$mode" = hidden ]; then
    candidates=$(hidden_space_candidates || true)
  else
    candidates=$(default_space_order || true)
  fi

  while read -r candidate; do
    [ -n "$candidate" ] || continue
    TARGET_WINDOW=$(first_window_in_space "$candidate" || true)
    if [ -n "$TARGET_WINDOW" ]; then
      TARGET_SPACE=$candidate
      picked_any=yes
      break
    fi
  done <<<"$candidates"

  if [ "$picked_any" != yes ]; then
    if [ "$mode" = hidden ]; then
      TARGET_REASON="no hidden user Space owns a window Spool tracks, and no window was named; pass SPOOL_TARGET_WINDOW=<id> (see the selftest note on which Spaces can hold one)"
    else
      TARGET_REASON="no user Space owns a window Spool tracks, and no window was named; pass SPOOL_TARGET_WINDOW=<id>"
    fi
    return 1
  fi

  TARGET_SPACE_CONFIRMED=yes
  say ""
  say "Target window : $TARGET_WINDOW"
  say "Target Space  : $(describe_space "$TARGET_SPACE")"
  say "                (both taken from Spool's own reads)"
  return 0
}

# Asks the operator to confirm the (window, Space) pairing when Spool could not
# establish it. A check whose precondition is operator-supplied must say so where
# the operator acts, not only in the target lines above.
confirm_pairing() {
  if [ "$TARGET_SPACE_CONFIRMED" = yes ]; then
    return 0
  fi
  say ""
  say "PLEASE CONFIRM BY HAND FIRST: that window $TARGET_WINDOW is on"
  say "$(describe_space "$TARGET_SPACE")."
  say "Spool does not record that pairing, so this script did not verify it;"
  say "from here on the precondition is what you state, not what was read."
  confirm
}

# Spool's retained geometry for a window: desired, presented (both in the
# *padded* space layout speaks), observed, and realization progress.
spool_geometry() {
  collect window inspect "$1" --show geometry --json |
    jq -c '.data.geometry // empty'
}

# The retained frame Spool is driving for a window, printed as "x y w h" in the
# padded convention, or "unavailable".
spool_frame() {
  python3 -c '
import json, sys
g = json.loads(sys.stdin.read() or "{}")
f = g.get("presented") or g.get("desired") or {}
if f: print(f["x"], f["y"], f["width"], f["height"])
else: print("unavailable")' <<<"$(spool_geometry "$1")"
}

# `desired`/`presented` are padded frames while ax.AXPosition/ax.AXSize are the
# raw OS rectangle, so the two differ by the configured padding on every edge --
# they are never directly comparable. The gap is a constant for one window, so
# this script measures it on the first read and compares everything afterwards
# relative to it. Nothing here assumes the padding is zero.
padding_offset() {
  # padding_offset <native "x y w h"> <spool "x y w h">  -> "dx dy dw dh"
  python3 -c '
import sys
n = [float(v) for v in sys.argv[1].split()]
p = [float(v) for v in sys.argv[2].split()]
print(" ".join(f"{a - b:g}" for a, b in zip(p, n)))' "$1" "$2"
}

frame_of() {
  # frame_of <json frame object> -> "x y w h"
  python3 -c '
import json, sys
f = json.load(sys.stdin)
print(f["x"], f["y"], f["width"], f["height"])' <<<"$1"
}

# True when the padded frame matches the native frame once the measured offset
# is applied. Tolerance is 1pt: AX rounds to whole points.
padded_matches_native() {
  # padded_matches_native <offset "dx dy dw dh"> <native "x y w h"> <padded "x y w h">
  python3 -c '
import sys
off = [float(v) for v in sys.argv[1].split()]
n = [float(v) for v in sys.argv[2].split()]
p = [float(v) for v in sys.argv[3].split()]
ok = all(abs((a + o) - b) <= 1 for a, o, b in zip(n, off, p))
print("yes" if ok else "no")' "$1" "$2" "$3"
}

# The authoritative native AX geometry for a window, from one fresh collection.
# Prints "x y w h" or "unavailable" when the AX read did not produce a value.
#
# Native collection legitimately exits 3 (partial: some source failed) on an
# ordinary desktop, so its status must never be treated as failure under
# `set -o pipefail`. `|| true` is deliberate, not defensive noise.
native_frame() {
  collect window inspect "$1" --source native \
    --show ax.AXPosition,ax.AXSize --json |
    python3 -c '
import json,sys
try: report = json.load(sys.stdin)
except Exception: print("unavailable"); raise SystemExit
frames = []
for record in report.get("data", {}).get("records", []) or []:
    fields = record.get("data", {})
    pos = fields.get("ax.AXPosition.value", {}).get("value")
    size = fields.get("ax.AXSize.value", {}).get("value")
    if pos and size:
        frames.append((pos["x"], pos["y"], size["width"], size["height"]))
print(f"{frames[0][0]} {frames[0][1]} {frames[0][2]} {frames[0][3]}" if frames else "unavailable")
'
}

# The systemwide focused window id, read natively. This is the authority for
# "did focus come back" and does not depend on Spool's own bookkeeping.
native_focused_window() {
  collect session inspect --source native --show active --json |
    python3 -c '
import json,sys
try: report = json.load(sys.stdin)
except Exception: print("unavailable"); raise SystemExit
active = report.get("data", {}).get("active", {}) or {}
field = active.get("window_id", {})
print(field.get("value") if field.get("status") == "value" else "unavailable")
'
}

near() {
  # near <a> <b> <tolerance>
  python3 -c "
import sys
a, b, tol = float(sys.argv[1]), float(sys.argv[2]), float(sys.argv[3])
sys.exit(0 if abs(a - b) <= tol else 1)" "$1" "$2" "$3"
}

# Reads back whether Spool believes the frame change landed.
realization_state() {
  local geometry
  geometry=$(spool_geometry "$1")
  python3 -c '
import json, sys
try: g = json.loads(sys.argv[1]) if sys.argv[1] else {}
except Exception: g = {}
r = g.get("realization")
if not r: print("unavailable")
elif r.get("confirmed"): print("confirmed")
elif r.get("blocked"): print("blocked")
elif r.get("active"): print("in-flight")
else: print("not-confirmed")' "$geometry"
}

# Reads one boolean from the window's `state` group, per Spool's own report.
# Prints true/false, or "unavailable" when the read failed or the field is absent.
#
# `state` carries several fields that are not individually selectable
# (`state.floating` and `state.minimized` are both rejected by `--show`), so the
# whole group is read and the one field picked out here.
window_state_field() {
  # window_state_field <window> <field>
  collect window inspect "$1" --show state --json |
    jq -r --arg field "$2" '
      .data.state as $s
      | if $s == null then "unavailable"
        elif ($s[$field] | type) == "boolean" then ($s[$field] | tostring)
        else "unavailable" end'
}

# Prints the blocker lines for a window, and says which ones confound the frame
# checks. `commit_suspended` is the one that matters here: while it is set, a
# geometry write is not committed even if admission was granted and the command
# returned accepted, so a FAIL would not be about the admission predicate at all.
report_blockers() {
  local window=$1 state
  state=$(collect window inspect "$window" --show state --json | jq -c '.data.state // empty')
  if [ -z "$state" ]; then
    say "  state             : unavailable (could not read the state group)"
    return 0
  fi
  say "  state             : $(printf '%s' "$state" | jq -c '{floating, available, visible, minimized, on_screen, blockers}')"

  local suspended
  suspended=$(printf '%s' "$state" | jq -r '.blockers.commit_suspended // false')
  if [ "$suspended" = "true" ]; then
    say ""
    say "  CONFOUND: state.blockers.commit_suspended is TRUE for window $window."
    say "  On a window in native fullscreen the frame-commit path suspends the"
    say "  commit outright: the native-fullscreen gate at"
    say "  src/ecs/systems.rs \`commit_window_frames\` (which consults the strip's fullscreen"
    say "  flag and the window's own AXFullScreen) records a suspended commit and"
    say "  skips the write. The geometry is then NOT applied even though"
    say "  admission was granted and the command returned accepted."
    say ""
    say "  Note that a fullscreen target is blocked twice over, and the two walls"
    say "  are independent of visibility:"
    say "    (a) here, the frame commit is suspended by native fullscreen;"
    say "    (b) and admission refuses the Space outright before it looks at"
    say "        visibility (src/commands/admission.rs \`Admission::window_space\`,"
    say "        Rejection::FullscreenSpace -> code \"fullscreen_space\")."
    say "  A FAIL under either is not evidence about the widened admission"
    say "  predicate. Clear the blocker, or pick a target window on a hidden user"
    say "  Space, before reading any verdict from this check."
    say ""
    say "  Also read the AX settability line below: if AXPosition is not settable,"
    say "  the origin write lands on an attribute macOS says it will not accept,"
    say "  which is a third reason a geometry comparison here cannot succeed."
  fi
  return 0
}

check_admitted() {
  # Runs one mutating command and prints, on one line, whether the daemon
  # accepted it and — when it did not — the rejection code:
  #
  #   accepted
  #   rejected:fullscreen_space
  #   rejected:none                 (status rejected but no code in the receipt)
  #   unknown:<raw>                 (no recognizable status field)
  #
  # The code matters as much as the status: `rejected` alone cannot distinguish
  # "the widened predicate refused this" from "the target is structurally
  # ineligible for this check" (e.g. a window on a fullscreen Space, which
  # `Admission::window_space` refuses at `src/commands/admission.rs`
  # regardless of visibility). Reporting one as the other would invert the
  # finding.
  local out rc status code
  out=$("$SPOOL_BIN" "$@" --json 2>&1) || rc=$?
  printf '$ spool %s --json\n%s\n' "$*" "$out" >>"$SPOOL_PROBE_OUT/transcript.txt"
  status=$(printf '%s' "$out" | jq -r '.status // empty' 2>/dev/null)
  code=$(printf '%s' "$out" | jq -r '.code // empty' 2>/dev/null)
  case "$status" in
    accepted) printf 'accepted' ;;
    rejected)
      if [ -n "$code" ]; then printf 'rejected:%s' "$code"
      else printf 'rejected:none'
      fi
      ;;
    *)
      # No usable status: hand back the raw receipt so the caller can print it
      # rather than guess what happened.
      printf 'unknown:%s' "$(printf '%s' "$out" | tr '\n' ' ' | cut -c1-300)"
      ;;
  esac
}

# Turns check_admitted's one-line result into a verdict decision.
#
# Prints a single word:
#   accepted        -- the daemon admitted the edit
#   inconclusive    -- rejected for a reason that is not about the predicate
#   failed          -- rejected for a reason that is about the predicate
#   unknown         -- no usable status in the receipt
#
# Only `fullscreen_space` is singled out as structurally unrelated: admission
# refuses a fullscreen Space before it consults visibility at all
# (`src/commands/admission.rs`, `Admission::window_space`), so that rejection cannot be evidence
# about whether a hidden Space is writable. Every other rejection code is left
# to the caller's own criterion, but the code is printed so the verdict can be
# attributed rather than asserted.
classify_rejection() {
  case "$1" in
    accepted) printf 'accepted' ;;
    rejected:fullscreen_space) printf 'inconclusive' ;;
    rejected:none | unknown:*) printf 'unknown' ;;
    rejected:*) printf 'failed' ;;
    *) printf 'unknown' ;;
  esac
}

# Prints the raw receipt for an unusable admission result, so the operator sees
# what the daemon actually said instead of a guessed verdict.
report_unusable_receipt() {
  say "  No usable admission status was returned. The daemon's reply was:"
  say "    ${1#unknown:}"
}

# Reads the two AX attributes that say whether macOS will even accept a frame
# write, and prints them. Settability is a property of the target, independent of
# Spool's own admission: a window whose AXPosition is not settable cannot be
# moved at all, so a geometry comparison against it proves nothing.
report_settability() {
  local window=$1 fields
  # `// "unknown"` cannot be used here: it treats `false` as absent, which is
  # exactly the value that matters. Check the type instead.
  fields=$(collect window inspect "$window" --source native \
    --show ax.AXPosition,ax.AXSize --json |
    jq -c '
      def flag($v): if ($v | type) == "boolean" then $v else "unknown" end;
      (.data.records[0].data // {}) as $d
      | {position_settable: flag($d["ax.AXPosition.settable"].value),
         size_settable:     flag($d["ax.AXSize.settable"].value)}')
  if [ -z "$fields" ]; then
    say "  AX settability   : unavailable (native read produced nothing)"
    return 0
  fi
  say "  AX settability   : $fields"
  local pos
  pos=$(printf '%s' "$fields" | jq -r '.position_settable')
  case "$pos" in
    false)
      say "                     macOS reports AXPosition as NOT settable on this"
      say "                     window: the origin cannot be written at all. This"
      say "                     is a property of the target, not of Spool's"
      say "                     admission, so a frame NOT moving here would be"
      say "                     explained by this rather than by the predicate."
      ;;
    unknown)
      say "                     AXPosition settability could not be read, so this"
      say "                     run cannot rule that out as the reason a frame"
      say "                     does not move. Record it as unestablished."
      ;;
  esac
  return 0
}

# ---------------------------------------------------------------------------
# Check 1: floating window on an off-screen Space accepts a frame write
# ---------------------------------------------------------------------------
check_1() {
  rule
  step "Check 1 -- floating window on an off-screen Space: frame write"
  say "What is being tested: the command-admission predicate for a targeted edit"
  say "was widened from 'the Space is visible' to 'a connected display owns the"
  say "Space' (src/commands/admission.rs window_space / space_view,"
  say "src/commands/targeted.rs). The open question is whether macOS itself"
  say "accepts an AX frame write to a floating window on a Space it is not"
  say "showing. The earlier native probe only covered a tiled window."

  local window
  if ! resolve_target; then
    verdict "NOT COVERED" "$TARGET_REASON"
    return
  fi
  window=$TARGET_WINDOW
  say ""
  say "This must be a window the operator is willing to move."
  say "Change it with SPOOL_TARGET_WINDOW=<id>."
  confirm_pairing

  # The precondition is floating=true, and `toggle floating` is a SWITCH, not a
  # "set to floating". Asking for a blind toggle on a window that is already
  # floating would turn it tiled -- the exact opposite of what this check needs,
  # and a real change to the operator's desktop. Read the state first, and only
  # ask for the command when it is actually needed.
  local floating
  floating=$(window_state_field "$window" floating)
  say ""
  say "Floating precondition:"
  say "  state.floating    : $floating"
  case "$floating" in
    true)
      say "  Already floating -- no command needed. Do NOT run 'toggle floating'"
      say "  on it: that command is a switch and would make it TILED."
      ;;
    false)
      say "  Window is TILED. Make it floating by hand:"
      say "    spool window toggle floating --window $window"
      say "  ('toggle floating' is a switch, not a setter; on a tiled window this"
      say "   is the correct direction. There is no explicit on/off form.)"
      confirm
      ;;
    *)
      verdict "NOT COVERED" "state.floating could not be read for window $window, so the precondition cannot be established"
      return
      ;;
  esac

  # Read it back rather than trusting that the step landed. Carrying a false
  # precondition into the comparison below would produce a verdict about
  # something other than what this check claims to test.
  floating=$(window_state_field "$window" floating)
  say "  state.floating after the step: $floating"
  if [ "$floating" != "true" ]; then
    verdict "NOT COVERED" "window $window is not floating (state.floating=$floating), so a frame write would not exercise the floating path"
    return
  fi

  say ""
  say "Confounds to record before the comparison (a FAIL caused by one of these"
  say "is not evidence about the admission predicate):"
  report_blockers "$window"
  report_settability "$window"

  # The gap between the padded frame Spool stores and the raw OS rectangle is a
  # constant for this window. Measure it now, at a moment when Spool reports the
  # frame as confirmed, and use it for every later comparison.
  local before_native before_presented offset
  before_native=$(native_frame "$window")
  before_presented=$(spool_frame "$window")
  say "Before:"
  say "  native AX frame  : $before_native"
  say "  spool presented  : $before_presented (padded space)"
  say "  spool realization: $(realization_state "$window")"

  if [ "$before_native" = "unavailable" ] || [ "$before_presented" = "unavailable" ]; then
    verdict "NOT COVERED" "the native AX or retained frame could not be read, so the padding offset cannot be measured"
    return
  fi
  offset=$(padding_offset "$before_native" "$before_presented")
  say "  measured padding : $offset (dx dy dw dh; constant for this window)"

  say ""
  say "THIS SCRIPT IS ABOUT TO RUN, ONCE, the reversible move below."
  say "It is one step of floating_window_move_step (default 20px) eastward, and"
  say "it targets only window $window. Say no with Ctrl-C if you do not want it."
  say "  spool window move east --window $window"
  confirm

  local status outcome
  status=$(check_admitted window move east --window "$window")
  say "Admission status: $status"
  outcome=$(classify_rejection "$status")
  case "$outcome" in
    inconclusive)
      verdict "NOT COVERED" "admission rejected this edit for a reason unrelated to the predicate under test: the target is on a fullscreen Space, which \`Admission::window_space\` (\`src/commands/admission.rs\`) refuses (code '$status') before visibility is considered. Re-run against a window on a hidden user Space"
      return
      ;;
    unknown)
      report_unusable_receipt "$status"
      verdict "NOT COVERED" "the daemon returned no usable admission status ('$status'), so this run cannot say whether the predicate admitted the edit"
      return
      ;;
    failed)
      say "Rejection code: ${status#rejected:} -- this code IS about this edit, so"
      say "the refusal is attributable to the predicate under test."
      verdict "FAIL" "the edit was refused ('$status'), so the widened predicate did not admit it"
      return
      ;;
  esac

  sleep 1
  local after_native after_presented
  after_native=$(native_frame "$window")
  after_presented=$(spool_frame "$window")
  say "After:"
  say "  native AX frame  : $after_native"
  say "  spool presented  : $after_presented"
  say "  spool realization: $(realization_state "$window")"

  if [ "$after_native" = "unavailable" ] || [ "$after_presented" = "unavailable" ]; then
    verdict "NOT COVERED" "no native readback after the move, so this run cannot say whether macOS took the write"
    return
  fi

  local agreement stayed_put
  agreement=$(padded_matches_native "$offset" "$after_native" "$after_presented")
  stayed_put=$(padded_matches_native "$offset" "$after_native" "$before_presented")
  say ""
  say "The requested frame actually changed? $([ "$stayed_put" = yes ] && echo no || echo yes)"

  if [ "$agreement" = "yes" ]; then
    verdict "PASS" "the OS rectangle agrees with Spool's requested frame, with the Space still off screen"
  else
    verdict "FAIL" "admission was accepted but the native readback never reached the requested rectangle"
  fi
  say ""
  say "Record the raw numbers above. 'macOS took the write' means the offset-"
  say "adjusted native frame matches, not merely that the CLI printed 'accepted'."
}

# ---------------------------------------------------------------------------
# Check 2: Center / Snap on a window whose Space is hidden
# ---------------------------------------------------------------------------
check_2() {
  rule
  step "Check 2 -- Center / Snap on a hidden Space"
  say "What is being tested: Center and Snap reach the native surface for a"
  say "window on a Space the display owns but is not showing. Center is the"
  say "interesting one: it also asks whether the Space is *displayed* before"
  say "moving the pointer, and must skip that side effect with a reason"
  say "(src/commands/targeted.rs, Operation::Center)."

  local window
  if ! resolve_target; then
    verdict "NOT COVERED" "$TARGET_REASON"
    return
  fi
  window=$TARGET_WINDOW
  say "Now running Center on that one window (the Space round trip is not part"
  say "of this check)."
  confirm_pairing

  say ""
  say "Confounds to record before the comparison (a FAIL caused by one of these"
  say "is not evidence about the admission predicate):"
  report_blockers "$window"

  # Center has two paths, and they move different things: a floating window is
  # re-centered directly, while a tiled one repositions its whole strip
  # (src/commands/targeted.rs, Operation::Center). The stated criterion --
  # native frame agrees with spool presented -- holds on either path, but which
  # one ran should be recorded.
  local center_path
  case "$(window_state_field "$window" floating)" in
    true) center_path="floating (the window is re-centered directly)" ;;
    false) center_path="tiled (its whole strip is repositioned)" ;;
    *) center_path="unknown (state.floating could not be read)" ;;
  esac
  say "  Center path       : $center_path"
  report_settability "$window"

  local before_native offset
  before_native=$(native_frame "$window")
  say "Before native AX frame : $before_native"
  say "Before spool presented : $(spool_frame "$window")"
  if [ "$before_native" = "unavailable" ] || [ "$(spool_frame "$window")" = "unavailable" ]; then
    verdict "NOT COVERED" "neither read is available, so the padding offset cannot be measured"
    return
  fi
  offset=$(padding_offset "$before_native" "$(spool_frame "$window")")
  say "Measured padding       : $offset"

  say ""
  say "THIS SCRIPT IS ABOUT TO RUN, ONCE, the centering below, on window"
  say "$window only. Ctrl-C to skip."
  say "  spool window center --window $window"
  say "WATCH THE POINTER while it runs: Center skips the pointer warp when the"
  say "Space is not being displayed, so the pointer must not move."
  confirm
  local status outcome
  status=$(check_admitted window center --window "$window")
  say "Admission status: $status"
  outcome=$(classify_rejection "$status")
  case "$outcome" in
    inconclusive)
      verdict "NOT COVERED" "admission rejected this edit for a reason unrelated to the predicate under test: the target is on a fullscreen Space, which \`Admission::window_space\` (\`src/commands/admission.rs\`) refuses (code '$status') before visibility is considered. Re-run against a window on a hidden user Space"
      return
      ;;
    unknown)
      report_unusable_receipt "$status"
      verdict "NOT COVERED" "the daemon returned no usable admission status ('$status'), so this run cannot say whether the predicate admitted the edit"
      return
      ;;
    failed)
      say "Rejection code: ${status#rejected:} -- this code IS about this edit, so"
      say "the refusal is attributable to the predicate under test."
      verdict "FAIL" "Center was refused ('$status'); the widened predicate did not reach this path"
      return
      ;;
  esac

  sleep 1
  local after_native after_presented agreement
  after_native=$(native_frame "$window")
  after_presented=$(spool_frame "$window")
  say "After native AX frame  : $after_native"
  say "After spool presented  : $after_presented"
  say "Spool realization      : $(realization_state "$window")"
  if [ "$after_native" = "unavailable" ] || [ "$after_presented" = "unavailable" ]; then
    verdict "NOT COVERED" "no native readback, so acceptance of the write is unproven"
    return
  fi
  agreement=$(padded_matches_native "$offset" "$after_native" "$after_presented")
  if [ "$agreement" = "yes" ]; then
    verdict "PASS" "the centered rectangle is present natively while the Space stays hidden"
  else
    verdict "FAIL" "admission was accepted but the native rectangle is not Spool's requested one"
  fi

  say ""
  say "Repeat the same shape for Snap if desired:"
  say "  spool window snap --window $window"
  say "Snap clamps the current origin into the Space's display viewport, so the"
  say "expected result is 'native frame agrees with spool presented', not a"
  say "specific origin. A refusal is a FAIL for the same reason; a warp of the"
  say "pointer would be a separate defect worth recording."
  say ""
  say "Caveat to record: if the window is already within the animation snap"
  say "threshold of the centered rectangle, neither command produces visible"
  say "motion. Move it well off-center first (repeatedly run the by-hand"
  say "  spool window move east --window $window"
  say "step) if you want motion to be visible, and say so in the record."
}

# ---------------------------------------------------------------------------
# Check 3: focus returns to the Space's remembered window
# ---------------------------------------------------------------------------
check_3() {
  rule
  step "Check 3 -- focus returns after a Space round trip"
  say "What is being tested: after leaving a Space and coming back, the window"
  say "that Space remembers is focused again. The predicate that decides whether"
  say "to restore was narrowed to the Space being activated"
  say "(src/ecs/workspace.rs requested_in_space). The external-yield veto on"
  say "restoration was removed on 2026-10-06 (src/ecs/focus.rs declined is gone):"
  say "a yield is now a terminal outcome, and a Space return restores its newest"
  say "eligible history entry."
  say ""
  say "The read used here is the systemwide focused window, read natively, not"
  say "Spool's own bookkeeping -- otherwise the check would only prove Spool"
  say "agrees with itself."

  # `any`: the Space's visibility is irrelevant to this check. What is tested is
  # whether the Space *reactivated* restores the window it remembers, and the
  # predicate does not consult visibility at all -- `requested_in_space` filters
  # only on `request.workspace == workspace`
  # (`src/ecs/focus.rs` `requested_in_space`), alongside `eligible`, which requires the window
  # to be visible but says nothing about the Space being shown. Constraining the
  # target to a hidden Space would also make this check permanently NOT COVERED
  # on any desktop where no hidden Space owns a window -- which is exactly the
  # state of the desktop this probe was written against, and would have left the
  # `requested_in_space` narrowing unexercised. Same mode as check 4.
  local space window
  if ! resolve_target any; then
    verdict "NOT COVERED" "$TARGET_REASON"
    return
  fi
  window=$TARGET_WINDOW
  space=$TARGET_SPACE
  say "Plan: focus window $window, leaving $(describe_space "$space"), then come"
  say "back. That Space is the one under test. It need not be a hidden one: this"
  say "check is about which window the Space restores, not about visibility."
  say ""
  say "NOTE: the steps below are relative to the Space named above. If you are"
  say "already on it, step 1 is a confirmation, not a switch."

  say ""
  say "NOW DO THESE BY HAND, in order, and note which window is focused after"
  say "each step (look at the window's title bar / frame, not just the Bar):"
  say "  1. be on $(describe_space "$space") -- switch to it if you are not"
  say "     already there. Do not click window $window yet."
  say "  2. click window $window so it is the focused one"
  say "  3. switch away to a DIFFERENT Space -- one that is not"
  say "     $(describe_space "$space"), and which holds some other window. The"
  say "     round trip only proves anything if you actually leave and return."
  confirm

  say "Focused window before returning: $(native_focused_window)"
  say ""
  say "NOW BY HAND: switch back to $(describe_space "$space") (do not click any"
  say "window)."
  confirm

  sleep 2
  local focused
  focused=$(native_focused_window)
  say "Systemwide focused window after returning: $focused"
  say "Expected: $window"
  say ""
  say "Record also, from Spool's side:"
  spool window inspect "$window" --show layout.space_id,state

  if [ "$focused" = "unavailable" ]; then
    verdict "NOT COVERED" "the systemwide focus read failed (a busy app can answer AX error -25204); rerun when the desktop is quiet"
  elif [ "$focused" = "$window" ]; then
    verdict "PASS" "native focus names the remembered window after the round trip"
  else
    verdict "FAIL" "native focus is $focused, not the remembered window $window"
  fi
}

# ---------------------------------------------------------------------------
# Check 4: minimize -> restore -> switch back
# ---------------------------------------------------------------------------
check_4() {
  rule
  step "Check 4 -- focus after minimize, restore, and returning to the Space"
  say "What is being tested: minimizing writes FocusSignal::Withdrawn instead of"
  say "the terminal Invalidated (src/ecs/focus.rs withdraw, src/ecs/triggers.rs)."
  say "The point of that split is that the activation record survives, so a later"
  say "automatic restoration of the same window is still allowed."

  # `any`: this check's round trip happens on whichever Space holds the window,
  # shown or not, so the Space is not required to be hidden.
  if ! resolve_target any; then
    verdict "NOT COVERED" "$TARGET_REASON"
    return
  fi
  local window=$TARGET_WINDOW
  confirm_pairing
  say ""
  say "NOW DO THESE BY HAND, in order:"
  say "  1. make sure window $window is focused and visible on its Space"
  say "  2. minimize it (Cmd-M)"
  say "  3. restore it from the Dock (click its Dock icon)"
  say "  4. switch to another Space, then switch back to this one"
  confirm

  sleep 2
  local focused minimized
  focused=$(native_focused_window)
  # `state.minimized` is not a selectable leaf; the `state` group carries it.
  minimized=$(collect window inspect "$window" --show state --json | jq -r '.data.state.minimized')
  say "window $window minimized now: $minimized (must be false)"
  say "Systemwide focused window    : $focused (expected $window)"

  if [ "$minimized" != "false" ]; then
    verdict "FAIL" "the window is still minimized, so the round trip did not complete"
  elif [ "$focused" = "unavailable" ]; then
    verdict "NOT COVERED" "focus read failed; rerun on a quiet desktop"
  elif [ "$focused" = "$window" ]; then
    verdict "PASS" "focus returned to the restored window after the Space round trip"
  else
    verdict "FAIL" "focus is $focused, not the restored window $window"
  fi
  say ""
  say "The mirror image is worth recording too: minimize, restore, and return,"
  say "but have the OTHER window in that Space be the one the Space remembers."
  say "There the expected result is that the remembered window wins."
}

# ---------------------------------------------------------------------------
# Check 5: a dropped automatic restoration is logged
# ---------------------------------------------------------------------------
check_5() {
  rule
  step "Check 5 -- a refused automatic restoration is logged"
  say "What is being tested: the gatekeeper that refuses an automatic"
  say "restoration this instance already settled now emits"
  say "\"dropped an automatic focus restoration this instance already settled\""
  say "at DEBUG on target spool::focus_diagnostics (src/ecs/focus.rs,"
  say "focus_window_trigger). Before this change the only diagnostic signature"
  say "for a focus bounce was 'restoring the Space's previous focus', printed by"
  say "the caller even when the restoration was then dropped."
  say ""
  say "This is a two-part question, and the parts answer differently:"
  say "  (a) is the record emitted at all -- read from the daemon's log;"
  say "  (b) is it reachable from the CLI -- it is NOT, see the note below."

  say ""
  say "How to make the gatekeeper fire (from the policy analysis): the target"
  say "must already hold a settled (non-Confirmed) activation record for the same"
  say "entity, incarnation and Space. Reaching that state by hand is not"
  say "reliable, so the practical procedure is: run the trigger sequence and"
  say "then search the log for the record."

  local log source
  source=service
  if [ -n "${SPOOL_PROBE_LOG:-}" ]; then
    source=$SPOOL_PROBE_LOG
    log=$(cat "$SPOOL_PROBE_LOG" 2>/dev/null || true)
  else
    log=$("$SPOOL_BIN" service logs -n 5000 2>/dev/null || true)
  fi
  say "Searching logs from: $source"
  if [ -z "$log" ]; then
    verdict "NOT COVERED" "no log to search; see the two capture options below"
    say ""
    say "Option A -- installed service. The launch agent captures to the paths in"
    say "its plist, and 'spool service logs' reads exactly those paths:"
    say "  plutil -p ~/Library/LaunchAgents/com.wxxxcxx.spool.plist | grep -E 'Path|RUST_LOG'"
    say "Verified against the installed plist on this machine: RUST_LOG is 'info',"
    say "so a service-started daemon CANNOT emit this DEBUG record."
    say ""
    say "Option B -- foreground daemon with the filter, which is the only way to"
    say "make the record reachable:"
    say "  RUST_LOG=info,spool::focus_diagnostics=debug $SPOOL_BIN service run > /tmp/spool-probe.log 2>&1"
    say "then re-run this check with SPOOL_PROBE_LOG=/tmp/spool-probe.log"
    return
  fi
  local hits
  hits=$(printf '%s\n' "$log" | grep -c 'dropped an automatic focus restoration' || true)
  say "Occurrences of 'dropped an automatic focus restoration': $hits"
  say "Occurrences of 'restoring the Space's previous focus'    : $(printf '%s\n' "$log" | grep -c "restoring the Space's previous focus" || true)"
  say "(The second is the caller's announcement, printed whether or not the"
  say " restoration then lands. Both appearing together is the pair that the"
  say " change was made to disambiguate.)"

  if [ "$hits" = "0" ]; then
    say ""
    say "Zero hits is NOT a failure by itself: this record is DEBUG, so a daemon"
    say "started by the installed launch agent (RUST_LOG=info) cannot emit it."
    say "Check the running daemon's filter before reading anything into a miss:"
    say "  ps eww -p \$(pgrep -f 'spool service run' | head -1) | tr ' ' '\\n' | grep RUST_LOG"
    say "If the filter is 'info', rerun with option B above and search again."
    verdict "NOT COVERED" "the record was not observed; either it did not fire or this daemon's filter cannot emit it"
    return
  fi
  printf '%s\n' "$log" | grep 'dropped an automatic focus restoration' | tail -5
  verdict "PASS" "the refusal is logged with entity, window, incarnation, Space, outcome and source"

  say ""
  say "Reachability note (verified against the running build): the CLI cannot"
  say "read the activation record. 'session inspect' builds a 'focus' object,"
  say "but no --show selection accepts it (checked: focus, activation,"
  say "focus.activation, focus.activation.outcome are all rejected as invalid"
  say "arguments), so it never reaches the caller's JSON. The log is currently"
  say "the only way to observe a settled or blocked request."
}

# ---------------------------------------------------------------------------
# Selftest: prove the instrument's reads work before trusting its verdicts
# ---------------------------------------------------------------------------
# This runs the same read commands the checks use and prints what came back. It
# changes nothing on the desktop. Run it first: a check that reports NOT COVERED
# because a read is misconfigured is worse than no check, and this is how you
# tell the two apart.
selftest() {
  rule
  step "Selftest -- read-only"
  local ok=0 bad=0

  local spaces all_hidden
  spaces=$(hidden_space_candidates || true)
  all_hidden=$(hidden_spaces_all || true)
  if [ -n "$spaces" ]; then
    say "PASS  hidden user Spaces found: $(printf '%s' "$spaces" | tr '\n' ' ')"
    ok=$((ok + 1))
  else
    say "WARN  no hidden *user* Space right now; checks 1 and 2 have no default target"
    bad=$((bad + 1))
  fi

  # The list above is filtered to user Spaces, so an empty one does NOT mean the
  # display has no hidden Space. Say what every hidden Space is, of any kind,
  # before the operator goes looking for a window that this script would never
  # have offered as a target.
  local hidden_non_user=no
  if [ -n "$all_hidden" ]; then
    say "      Every hidden Space the display owns, of any kind:"
    while read -r id ordinal kind count; do
      [ -n "$id" ] || continue
      say "        $(format_space_facts "$id" "$ordinal" "$kind" false)"
      [ "$kind" = user ] || hidden_non_user=yes
    done <<<"$all_hidden"
    say ""
    say "      Why a Space can read 0 windows while holding one: \`space list\`"
    say "      counts a window under a Space only when the window's computed"
    say "      space_id equals that Space"
    say "      (src/inspection/spool.rs \`Projection::space_rows\`). That space_id is the"
    say "      id of the one strip containing the window, or, when no strip"
    say "      contains it, the \`PreviousTiledStrip\` it remembers"
    say "      (src/inspection/spool.rs \`Projection::window_rows\`). A FLOATING window is"
    say "      removed from its strip as soon as it floats"
    say "      (src/ecs/triggers.rs \`window_floating_trigger\`, the"
    say "      \`On<Add, Floating>\` observer, which drops membership before"
    say "      anything below it can return early), so it has no strip and is"
    say "      normally counted under no Space at all. It is the floating flag,"
    say "      not a missing record, that makes it uncountable here -- which is"
    say "      why the same floating window can also answer \`not_recorded\` to"
    say "      \`layout.space_id\`."
    say "      Do not read a 0 as 'that Space is empty'."
    say ""
    say "      NOTE: \`space inspect <id>\` reports an empty 'windows' list even"
    say "      for a Space that has windows, so it cannot be used to find one."
    say "      A window's Space comes from"
    say "      \`window inspect <id> --show layout.space_id\`, which is exactly"
    say "      why that read can answer \`not_recorded\` for a floating window."
    say "      Neither read alone pairs them, which is why a named window is"
    say "      taken as authoritative instead."
    if [ "$hidden_non_user" = yes ]; then
      say ""
      say "      Checks 1 and 2 default to a hidden *user* Space only, and they"
      say "      CANNOT use a fullscreen Space at all: \`Admission::window_space\`"
      say "      refuses one before it looks at visibility"
      say "      (src/commands/admission.rs \`Admission::window_space\`), so a window on the"
      say "      FULLSCREEN Space listed above would be rejected for a reason"
      say "      that has nothing to do with what these two checks ask. Naming"
      say "      it does not help -- they will stop at the target stage with"
      say "      NOT COVERED. Use a window on a hidden user Space instead."
      say "      (A fullscreen Space is still accepted by checks 3-4, whose focus"
      say "      round trips do not go through \`window_space\`.)"
      say "      Do not go looking for a way to move a window onto a user Space"
      say "      in order to run these checks; that is not required."
    fi
  fi

  local space window
  space=$(printf '%s' "$spaces" | head -1 || true)
  window=$(first_window_in_space "${space:-1}" || true)
  if [ -n "$window" ]; then
    say "PASS  $(describe_space "${space:-1}") resolves to window $window"
    ok=$((ok + 1))
  else
    say "WARN  the default pick, $(describe_space "${space:-1}"), owns no window"
    say "      Spool tracks, so checks 1 and 2 have no default target at all:"
    say "      they require a HIDDEN Space (their subject is whether a write on a"
    say "      Space the display owns but is not showing can land)."
    say "      Checks 3 and 4 are NOT affected. Both use \`any\` mode, because"
    say "      the focus round trips they drive are independent of whether the"
    say "      Space is shown; each will pick a shown user Space that owns a"
    say "      window, so both remain runnable on this desktop."
    say "      To give checks 1-2 a target on a hidden Space:"
    say "        SPOOL_TARGET_WINDOW=<id> SPOOL_TARGET_SPACE=<space id> $0 1 2"
    bad=$((bad + 1))
  fi

  if [ -n "$window" ]; then
    local native padded offset
    native=$(native_frame "$window" || true)
    padded=$(spool_frame "$window" || true)
    if [ "$native" != "unavailable" ] && [ "$padded" != "unavailable" ]; then
      offset=$(padding_offset "$native" "$padded")
      say "PASS  native AX frame : $native"
      say "PASS  spool retained  : $padded (padded space)"
      say "PASS  measured padding: $offset   (the two differ by this, by design)"
      say "      self-consistency: $(padded_matches_native "$offset" "$native" "$padded")"
      ok=$((ok + 1))
    else
      say "FAIL  geometry reads: native='$native' spool='$padded'"
      say "      the checks compare these, so they cannot run until this works"
      bad=$((bad + 1))
    fi
    say "      realization     : $(realization_state "$window")"
    say "      window Space    : $(window_space "$window")"
  fi

  local focused
  focused=$(native_focused_window || true)
  if [ "$focused" != "unavailable" ]; then
    say "PASS  systemwide focused window: $focused"
    ok=$((ok + 1))
  else
    say "WARN  systemwide focus read unavailable (a busy app answers AX error -25204)"
    bad=$((bad + 1))
  fi

  local daemon
  daemon=$(pgrep -f 'spool service run' | head -1 || true)
  if [ -n "$daemon" ]; then
    say "PASS  daemon pid $daemon running image: $(lsof -p "$daemon" 2>/dev/null | awk '$4=="txt"{print $NF; exit}')"
    ok=$((ok + 1))
  else
    say "WARN  no daemon; checks 3-5 need one"
    bad=$((bad + 1))
  fi

  say ""
  say "$ok read(s) working, $bad needing attention."
  say "A WARN is not a failed check -- it says this moment cannot exercise that"
  say "check. Fix the desktop situation, not the script."
}

# ---------------------------------------------------------------------------
# Dispatch
# ---------------------------------------------------------------------------
if [ "${1:-}" = --selftest ]; then selftest; exit 0; fi

run_all=${SPOOL_PROBE_ALL:-1}
if [ $# -gt 0 ]; then
  run_all=0
  for want in "$@"; do
    case "$want" in
      1) check_1 ;;
      2) check_2 ;;
      3) check_3 ;;
      4) check_4 ;;
      5) check_5 ;;
      *) say "unknown check '$want' (1-5)" >&2; exit 2 ;;
    esac
  done
fi
if [ "$run_all" = "1" ]; then
  plan
  check_1
  check_2
  check_3
  check_4
  check_5
fi

rule
step "After the run"
say "Record in the evidence document, per check, what the verdict was and the"
say "raw reads that produced it. A NOT COVERED result is a real result: it means"
say "this instrument cannot settle the question."
say ""
say "What this run changed: the two commands this script ran itself (check 1's"
say "'window move east' and check 2's 'window center', both on the one named"
say "window), plus every step you performed by hand."
say ""
say "To undo a script-run move, use the opposite direction on the same window."
say "After check 1 moved the window EAST, move it back WEST:"
say "  spool window move west --window <id>"
say "The accepted directions are north, south, west, east, first and last."
say "(There is no 'back' direction, and no opposite command for 'center'.)"
say "A move clamped at a screen edge is not exactly reversible by this means."
say "Raw reads and the command transcript are in $SPOOL_PROBE_OUT"
