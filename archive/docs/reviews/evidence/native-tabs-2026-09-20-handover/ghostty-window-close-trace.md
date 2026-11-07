# Ghostty normal-window-close: concrete observed ordering

Date 2026-09-20. Workdir `/Users/W/.orca/workspaces/spool/cowfish`. Runtime NOT
edited. Daemon PID **25216**, binary inode **99693248** = on-disk fixed build
`3ef0ce059310b9dc4274d1611811f6f9d9faa2b47550275552ed17ff35341eeb`.

Second fixture used for this capture (user asked for a fresh one):
**PID 61673** Ghostty, own `--config-file=/tmp/spool-acc3/fixcfg2/config`
(`window-save-state = never`). Its only window was **75671**, in Space 1.

First fixture (PID 69799, window 75366) is **left running and untouched**; its
evidence is in `/tmp/spool-acc3/close-ghostty.jsonl`.

Log source: daemon stdout/stderr are `/dev/ttys007` (PTY from the process
manager), read via `hub logs name=spool-verify`. Timestamps are UTC; local =
UTC+8. The buffer rotates fast (Safari process spam), so this run was captured
within seconds of the action.

## What was done

Single normal whole-window close, **not** a tab close:

```
orca computer hotkey --app pid:61673 --key CmdOrCtrl+Shift+W   # ok=true
```
sent at `00:03:52.203Z`–`00:03:52.411Z`.

## Observed after the close

```
$ axprobe 61673
AX windows: 0
$ spool window list --pid 61673 --json
{"id":75671,"available":false}
$ spool space layout inspect --space 1 --json
… {"id":10,"ordinal":3,"windows":[{"id":75671,"available":false}]} …
```

So: **AX window list is empty, native surface still exists
(`cgprobe`: 75671 onscreen=false), and Spool still holds 75671 in column 10 as
`available:false`.**

## The decisive log facts for 75671

Registered but never fired / never removed:

```
00:03:34.859110Z DEBUG spawn_window_trigger:ax_observer_registration ... app.rs:766:
   adding AXUIElementDestroyed AXUIWrapper 0xabb89a580 pid=61673
   which=Window(75671, 1668306680) element=AXUIWrapper observer=0xabb89a580
```

That observer registration is the **only** lifecycle line for 75671. Exhaustive
searches over the retained log found none of:

- `SpaceWindowDestroyed space = 1, window_id = 75671`  — absent
- `AXUIElementDestroyed` callback / `window_destroyed_trigger` for 75671 — absent
- `removing AXUIElementDestroyed ... target=75671` — absent
- `WindowClosed` / `804` for 75671 — absent
- `defer_retirement` / `release_retirements` — no debug line exists at those
  call sites, so staging activity is not directly observable in this build

For contrast, the *tab* path in the same daemon does print removal + re-add on
every handover (`replace_target: ... removing/adding AXUIElementDestroyed`), and
`SpaceWindowDestroyed` lines are abundant for other windows (e.g.
`00:03:18.161927Z SpaceWindowDestroyed space = 1, window_id = 73451`). The
absence for 75671 is therefore a real gap in signalling, not a logging filter.

Last pre-close line for 75671 is the routine per-second admission at
`00:03:51.827181Z`. After the close, focus observation degrades to
`observed: Unresolved` at `00:03:52.824484Z` — the entity is still tracked.

## Reading

Consistent with the operator's read-only finding: this is a **missing teardown
observation / lifecycle** problem, not proof of a deferred-retirement leak.
`release_retirements` drops an entry once entity/id/incarnation no longer
matches, so a stale entry cannot by itself keep firing. What is missing here is
any signal that would *cause* disposal: no `SpaceWindowDestroyed` for 75671, and
no AX `AXUIElementDestroyed` callback for the observer that was registered.

Two candidate signals were expected and neither was observed:

1. `SpaceWindowDestroyed space=1 window_id=75671` from the SLS/notify path, and
2. an `AXUIElementDestroyed` callback on the registered observer.

Both are absent within seconds of a close where the app's AX window list is
already empty.

## Minimal close repro

```
# fresh fixture with isolated config (do not reuse the preserved one)
mkdir -p /tmp/spool-acc3/fixcfgN
printf 'window-save-state = never\nwindow-new-tab-position = current\nconfirm-close-surface = false\n' \
  > /tmp/spool-acc3/fixcfgN/config
cd /tmp && XDG_CONFIG_HOME=/tmp/spool-acc3/fixcfgN \
  open -na Ghostty.app --args --config-file=/tmp/spool-acc3/fixcfgN/config
sleep 3
PID=$(pgrep -f 'config-file=/tmp/spool-acc3/fixcfgN')
WID=$(spool window list --pid "$PID" --json | jq -r '.data[0].id')
spool window focus "$WID"
orca computer hotkey --app "pid:$PID" --key CmdOrCtrl+Shift+W --json --no-screenshot
sleep 3
/tmp/spool-native-tab-verify2/axprobe "$PID"      # expect: AX windows: 0
spool window list --pid "$PID" --json             # observed: available=false, still listed
spool space layout inspect --space 1 --json       # observed: column still holds WID
```

Result observed twice: PID 69799/75671-equivalent (window 75366, column 1) and
PID 61673 (window 75671, column 10).

## Timing note / limits

- The retention is **not** bounded at 100 ms: 75366 was still `available:false`
  in column 1 for at least 8.6 s across 33 dense samples
  (`/tmp/spool-acc3/close-ghostty.jsonl`, `after-00` … `after-29`).
- **Both windows were eventually disposed and both columns disappeared.** At
  `00:04:37Z` Space 1 had 8 columns and neither 75366 nor 75671 appeared
  anywhere in `window list`. So this is *delayed*, not permanently stranded:
  - 75366 (first fixture, close ≈ `23:59:34Z`): gone by `00:02:26Z` → ≥ ~2.8 min
  - 75671 (second fixture, close = `00:03:52Z`): gone by `00:04:37Z` → ≤ 45 s
- Measured retention is therefore **seconds-to-minutes**, versus the pre-fix
  behaviour where a whole-window close removed its column within the first
  dense sample (~0.12 s) — see
  `steps-g1-cleanup.jsonl.gz`, `cleanup-pre-02 → cleanup-closewindow-00`
  removing column 9. That difference is a behaviour change on the normal close
  path and is worth the operator's attention.
- While retained, the closed window still occupies a strip slot: other Space-1
  windows were pushed right (several settled at `x=1911`, off the 1920-wide
  display) until disposal completed and the layout re-flowed.
- Whether the eventual disposal came from a late SLS/AX teardown or from a
  periodic reconcile sweep is **not** established by this trace; no
  `SpaceWindowDestroyed` for either window was found.
- No instrumented AX-root validity probe was run; that is the next step the
  operator proposed and requires a build/instrumentation decision.

## Preserved, not cleaned

- PID 69799 + window 75366 (first fixture, closed): still present in Spool as
  available=false.
- PID 61673 + window 75671 (second fixture): AX 0 windows, still tracked.
- `/tmp/spool-acc3/close-ghostty.jsonl` — 33 samples across the first close.
- `/tmp/spool-acc3/ghostty-close-notes.md` — this file.

No process was quit; no runtime source was edited.
