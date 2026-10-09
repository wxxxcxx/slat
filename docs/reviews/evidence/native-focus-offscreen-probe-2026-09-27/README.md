# Native focus + off-screen Space probe — guided checklist (PREPARED, NOT RUN)

Date: 2026-09-27
Status: **preparation only. No check has been executed. Nothing below is a result.**

Companion script: [`scripts/probe-native-focus-and-offscreen.sh`](../../../../scripts/probe-native-focus-and-offscreen.sh)
(referred to below as "the script"). This document is the file the script's header points at. It
states, per check, what is being tested, what the mock suite already proves, what
the mock suite cannot prove, and how the operator reads the result on a real
desktop.

This document is written by reading the script; every claim about script
behaviour is transcribed from it, and every claim about the CLI grammar was
re-checked against the repository's own argument parser. Discrepancies found
while writing it are listed under [Defects found](#defects-found-while-writing-this-document).

## What the script is

A **guided checklist**, not an automatic test. It:

- performs the read-only `spool` and native system reads itself;
- prints the exact command for each desktop-mutating step;
- waits for the operator to perform that step and confirm;
- reads the result back and prints a verdict against a stated criterion.

It never kills a process, never edits a config file, never installs or restarts
a service, and never switches Spaces on its own.

**Two exceptions to "reads only", stated plainly.** The script itself runs two
mutating commands, in each case after a confirming prompt:

| Where | Command it runs itself | Line |
|---|---|---|
| Check 1 | `spool window move east --window <id>` (one `floating_window_move_step`, default 20 px) | `check_1` |
| Check 2 | `spool window center --window <id>` | `check_2` |

Everything else — toggling floating, switching Spaces, minimizing, restoring,
clicking windows — is performed by the operator by hand. The script's own
closing text says "Nothing was changed by this script except the window moves
you performed by hand", which does not describe those two commands; see
[Defects found](#defects-found-while-writing-this-document), item D4.

Because the script cannot prove anything by itself, **every verdict is derived
from reads printed next to it**. A question a read cannot settle is reported as
`NOT COVERED`, never as a pass.

## How to run it

```sh
scripts/probe-native-focus-and-offscreen.sh            # every check, in order
scripts/probe-native-focus-and-offscreen.sh --list      # print the plan only, change nothing
scripts/probe-native-focus-and-offscreen.sh --selftest  # prove the reads work, change nothing
scripts/probe-native-focus-and-offscreen.sh 3 5         # run only the named checks
```

| Variable | Default | Meaning |
|---|---|---|
| `SPOOL_BIN` | `<repo>/target/debug/spool` | the CLI under test; the script refuses to start if it is not executable |
| `SPOOL_PROBE_OUT` | `/tmp/spool-native-probe-<stamp>` | where the baseline snapshots and the command transcript are written |
| `SPOOL_TARGET_WINDOW` | a window Spool tracks on a chosen Space | the window under test, for checks 1–4. When set, it is **authoritative**: the script derives the Space from this window instead of picking a Space independently |
| `SPOOL_TARGET_SPACE` | derived from `SPOOL_TARGET_WINDOW`, else picked | the Space under test. Needed only when the window's Space cannot be derived — a floating window's Space is often not recorded (see [Space identity](#space-identity-ids-versus-bar-positions)) |
| `SPOOL_PROBE_LOG` | unset | a log file to search instead of `spool service logs`, for check 5 |
| `SPOOL_PROBE_ALL` | `1` | set to `0` to suppress the automatic run-everything path |

Run `--selftest` first. It runs the same reads the checks use and prints what
came back. A check that reports `NOT COVERED` because a read is misconfigured is
worse than no check, and the selftest is how the two are told apart. A `WARN`
from the selftest is not a failed check: it says the desktop cannot exercise
that check at this moment.

**What constitutes a target.** Checks 1–2 need a window on a Space the display
owns but is **not showing** — that hidden state is the thing being tested.
Checks 3–4 are about focus surviving a round trip, which is independent of
whether the Space is shown, so they accept any Space. When no window is named the
script picks one itself, honoring that split: for checks 1–2 the first hidden
**user** Space that owns a tracked window; for checks 3–4 the first user Space
that owns one, preferring a shown Space.

**A fullscreen Space is never usable by checks 1–2, even by name.** They are not
merely skipped by the automatic pick: `Admission::window_space` refuses a
fullscreen Space before it consults visibility
(`src/commands/admission.rs` `Admission::window_space`), so a window there cannot answer what those
two checks ask, and naming it only produces `NOT COVERED`. Checks 3–4 do accept
one, because their focus round trips do not go through `window_space`.

**A named window is not silently paired with a guessed Space.** If
`SPOOL_TARGET_WINDOW` is set and its Space cannot be derived, the script says so
and stops with `NOT COVERED` rather than substituting the default pick. That
substitution is what produced contradictory guidance: an operator naming a
window on a fullscreen Space would otherwise be told to switch to a user Space
and "click" a window that is not there. When the pairing cannot be verified, the
verdict's precondition is what the operator confirms, and the script says so.

## Space identity: ids versus Bar positions

Spool's Space **id** and a Space's **Bar position** are different numbers, and
conflating them misleads. On the machine this probe was written against, the
three Spaces are:

| Space id | Bar position | kind | shown |
|---|---|---|---|
| 1 | 1st | user | yes |
| 3 | **2nd** | user | no |
| 16 | **3rd** | **fullscreen** | no |

So "Space 3" is the *second* Space in the Bar, and the *third* Space is a
fullscreen one with a different id entirely. The script therefore never prints a
bare "Space N": it prints `Space id 3 (2nd in the Bar, a user Space, hidden)`,
naming the id, the Bar position, the kind and whether it is hidden. Any `Space`
mentioned in this document means a Spool Space **id** unless it says "in the
Bar".

**A window's Space cannot always be read back.** `window inspect <id> --show
layout.space_id` returns a recorded id for a tiled window but a `not_recorded`
marker for many floating ones. That is why `SPOOL_TARGET_SPACE` exists, and why
the script asks the operator to confirm rather than assuming.

The confirming prompt (`confirm`) blocks only when stdin is a terminal. Piped
in, the script degrades to print-only and says so, so the manual steps must then
be done by hand without a pause.

**The daemon under test is a separate process from the CLI.** Checks 3, 4 and 5
need a running `spool service run`, and check 5 additionally needs that daemon
started with the debug filter:

```sh
RUST_LOG=info,spool::focus_diagnostics=debug target/debug/spool service run
```

The script prints the daemon's pid and mapped image at startup so the operator
can see whether that build is the one being probed.

## The five checks

Each check is one section below, in the script's own order (its `plan()`), with
its own `check_N()` text transcribed. The four required statements per check are
marked **Tested**, **Mock proves**, **Mock cannot** and **On device**.

---

## Check 1 — floating window on an off-screen Space accepts a frame write

Script section: `check_1`.

**Tested.** The command-admission predicate for a targeted edit was widened from
"the Space is visible" to "a connected display owns the Space"
(`src/commands/admission.rs` `window_space` / `space_view`,
`src/commands/targeted.rs`). The open question is whether macOS itself accepts an
AX frame write to a **floating** window on a Space it is not showing.

**Mock proves.** Transcribed from the script: "The earlier native probe only
covered a tiled window." That is the whole of the script's statement of prior
coverage for this check — the widened predicate's floating-window path has not
been exercised natively.

**Mock cannot.** Whether the operating system accepts the write. This is a
question about macOS's response to an AX position/size write on a window whose
Space the display is not showing; a mock can only prove what the daemon sends,
not what the window server does with it.

**On device.**

- Target: a window on a **hidden user** Space. A fullscreen Space is refused
  (see below) — not because visibility is wrong, but because admission rejects
  it before consulting visibility at all.
- **Floating precondition, read before it is asked for.** The script reads
  `state.floating` and asks the operator to toggle only when it is `false`.
  `toggle floating` is a **switch, not a setter** — on a window that is already
  floating it makes it *tiled*, the opposite of what this check needs. When the
  window is already floating the script says so and warns against running the
  toggle. Either way it **reads the state back** and reports
  `NOT COVERED` unless `state.floating` is `true`, so a wrong precondition
  cannot carry into the comparison.
- **Confounds are printed, not assumed away.** The script prints the `state`
  group (including every `blockers` field) and the target's AX settability
  before the comparison. If `state.blockers.commit_suspended` is `true`, it
  prints a dedicated notice. On this machine that blocker is **caused by native
  fullscreen**: the frame-commit path skips the write at the native-fullscreen
  gate (`src/ecs/systems.rs` `commit_window_frames`, which consults the strip's fullscreen
  flag and the window's own `AXFullScreen`) and records a suspended commit. The
  notice says so, and adds that a fullscreen target is **blocked twice over by
  two independent walls**, neither related to visibility:

  1. the frame commit is suspended by native fullscreen (`src/ecs/systems.rs` `commit_window_frames`);
  2. admission refuses the Space before it looks at visibility
     (`src/commands/admission.rs` `Admission::window_space`).

  **A FAIL under either is not evidence about the admission predicate.**
- **AX settability is printed as a third independent obstacle.** On this
  machine the only floating window has `AXPosition.settable: false` and
  `AXSize.settable: true` (verified against the live CLI). The origin write
  therefore lands on an attribute macOS says it will not accept, so a frame that
  does not move is explained without reference to Spool at all.
- **A fullscreen Space cannot answer this check, and is refused as a target.**
  `Admission::window_space` rejects a fullscreen Space outright
  (`src/commands/admission.rs` `Admission::window_space`, `Rejection::FullscreenSpace` → code
  `fullscreen_space`) **before it consults visibility**. So a window on one is
  structurally ineligible: a rejection there is not evidence about whether a
  hidden Space is writable. The script therefore stops with `NOT COVERED` at the
  target stage when the named Space is fullscreen, rather than running the
  command and mislabelling its rejection.
- **Every rejection prints its `code`.** `check_admitted` reports
  `accepted`, or `rejected:<code>`, or `rejected:none` / `unknown:<raw receipt>`
  when the reply carries no usable status. Routing:
  - `fullscreen_space` → **NOT COVERED**, because it is unrelated to the predicate;
  - any other code → **FAIL**, with the code printed, so the refusal is
    attributable rather than merely asserted;
  - no usable status → the raw receipt is printed and the result is
    **NOT COVERED**, never a guess.

  A bare `rejected` cannot distinguish "the widened predicate refused this" from
  "the target was never eligible", and reporting the second as the first inverts
  the finding.
- The script measures the constant gap between Spool's padded frame and the raw
  OS rectangle once, then compares everything relative to it. Padding is never
  assumed to be zero.
- The script then runs **one** `window move east` (after a confirming prompt).
- **FAIL** — admission was rejected with a code that *is* about this edit, or
  admission was accepted but the offset-adjusted native readback never reached
  the requested rectangle.
- **NOT COVERED** — the target Space is fullscreen; `state.floating` could not be
  read, or is not `true` after the step; no named window and no hidden user Space
  owns a tracked window; a named window's Space cannot be derived and no
  `SPOOL_TARGET_SPACE` was given; the named Space is shown; the daemon returned
  no usable admission status; or either the native frame or the retained frame
  could not be read before or after the move, so the comparison cannot be made.
- **PASS** — with the Space still off screen, the offset-adjusted native
  rectangle matches Spool's requested frame (tolerance 1 pt; AX rounds to whole
  points).
- The script also prints whether the requested frame actually changed, so a
  move that produced no motion is visible in the record.
- When Spool does not record the window's Space, the script prints
  `UNCONFIRMED PAIRING` and asks the operator to confirm before proceeding. That
  confirmation is a precondition the operator supplied, not a fact the script
  read — the record must say so.
- Operator must record the raw numbers. "macOS took the write" means the
  offset-adjusted native frame matches, not merely that the CLI printed
  `accepted`.

## Check 2 — Center / Snap on a window whose Space is hidden

Script section: `check_2`.

**Tested.** Center and Snap reach the native surface for a window on a Space the
display owns but is not showing. Center is the interesting one: it also asks
whether the Space is *displayed* before moving the pointer, and must skip that
side effect with a reason (`src/commands/targeted.rs`, `Operation::Center`;
`src/commands/admission.rs` `visible_display_for_space`).

**Mock proves.** Transcribed from the script: the same two files as check 1.
The script states no further mock coverage for Center/Snap on a hidden Space;
the pointer-warp decision and the native rectangle are what remain open.

**Mock cannot.** Whether the centered rectangle is actually present natively
while the Space stays hidden, and whether the pointer stayed put. Both are
observations about the live desktop.

**On device.**

- The script runs **one** `spool window center --window <id>` (after a
  confirming prompt), on that window only.
- Like check 1, it prints the window's `state` group and AX settability, and
  flags a suspended frame commit as a confound before the comparison. A FAIL
  while `state.blockers.commit_suspended` is `true` is not evidence about the
  admission predicate.
- Like check 1, a **fullscreen** Space is refused at the target stage and a
  `fullscreen_space` rejection is reported as `NOT COVERED`, not as a FAIL —
  `window_space` refuses a fullscreen Space before consulting visibility. Other
  rejection codes print their code and remain a FAIL; an unusable receipt prints
  the raw reply and is `NOT COVERED`.
- It also prints which Center path ran. Center is not one operation: a **floating**
  window is re-centered directly, while a **tiled** one repositions its whole
  strip (`src/commands/targeted.rs`, `Operation::Center`). The stated criterion —
  "native frame agrees with spool presented" — holds on either path, but the
  record should say which one was exercised, because the two prove different
  things about the widened predicate.
- **WATCH THE POINTER while it runs** — Center skips the pointer warp when the
  Space is not being displayed, so the pointer must not move. A warp is a
  separate defect worth recording.
- **FAIL** — Center was refused with a code that *is* about this edit; or
  admission was accepted but the native rectangle is not Spool's requested one.
- **NOT COVERED** — the target Space is fullscreen; no named window and no hidden
  user Space owns a tracked window; a named window's Space cannot be derived and
  no `SPOOL_TARGET_SPACE` was given; the named Space is shown; the daemon returned
  no usable admission status; both reads unavailable so the padding offset cannot
  be measured; or no native readback after the command.
- **PASS** — the centered rectangle is present natively while the Space stays
  hidden (offset-adjusted match, tolerance 1 pt).
- **Snap** is a manual follow-up with the same shape:
  `spool window snap --window <id>`. The expected result is "native frame agrees
  with spool presented", **not** a specific origin — Snap clamps the current
  origin into the Space's display viewport. A refusal is a FAIL for the same
  reason; a pointer warp would be a separate defect.
- **Caveat to record:** if the window is already within the animation snap
  threshold of the centered rectangle, neither command produces visible motion.
  Move it well off-center first (repeated by-hand `window move east`) and say so
  in the record.

## Check 3 — focus returns to the Space's remembered window

Script section: `check_3`.

**Tested.** After leaving a Space and coming back, the window that Space
remembers is focused again. The predicate that decides whether to restore was
narrowed to the Space being activated (`src/ecs/focus.rs`
`requested_in_space`, used by `src/ecs/workspace.rs`
`restore_focus_on_space_activation`), and an external yield now vetoes only
*restoration* of that target (`src/ecs/focus.rs` `declined`，2026-10-06 已删除).

**Mock proves.** Transcribed from the script: the narrowing of the predicate and
the `declined` veto. The check's read is deliberately the **systemwide focused
window, read natively**, not Spool's own bookkeeping — "otherwise the check
would only prove Spool agrees with itself."

> **修订（2026-10-06）**：`declined` 位与让权否决已删除，`FocusCoordinator::navigation_entity` 与每 Space `selection` 也已删除。让权现在只是终态激活结果，不再否决 Space 恢复；恢复读该 Space 历史的最新合格项。上文记录的是当时的行为，按原样保留。

**Mock cannot.** Which window macOS actually gives focus to after a real Space
round trip. A mock has no window server and no Space activation.

**On device.**

- This check runs in **`any` mode**: the Space's visibility is irrelevant to
  what it tests. `requested_in_space` filters only on
  `request.workspace == workspace` (`src/ecs/focus.rs` `requested_in_space`), and the
  accompanying `eligible` predicate requires the *window* to be visible, not the
  Space to be shown (`src/ecs/workspace.rs` `restore_focus_on_space_activation`
  内的 `eligible` 闭包). So the round trip is
  meaningful on a shown Space, and with no window named the script picks one
  (in practice a Space the operator can see). This matches check 4.
- Operator does, in order, by hand:
  1. **be on** the named Space — switch to it if not already there. (It is often
     the Space you are already on; then this step is a confirmation, not a
     switch.) Do not click the target window yet.
  2. click the target window so it is the focused one;
  3. **switch away to a different Space** — not the one named, and one that holds
     some other window. The round trip only proves anything if you actually
     leave and return.
- Then, by hand: switch back to the named Space **without clicking any window**.
- **PASS** — the natively read systemwide focused window id equals the
  remembered window id.
- **FAIL** — it is some other window.
- **NOT COVERED** — the systemwide focus read failed (a busy app can answer AX
  error `-25204`); rerun on a quiet desktop. Also NOT COVERED when no window is
  named and no user Space owns a tracked window, or when a named window's Space
  cannot be derived and no `SPOOL_TARGET_SPACE` was given.
- The operator should also record Spool's own side. The script prints
  `window inspect <id> --show layout.space_id,state` for this (defect D1 was that
  this command used `state.focused`, which the CLI rejects; it is now `state`).

## Check 4 — focus after minimize, restore, and returning to the Space

Script section: `check_4`.

**Tested.** Minimizing writes `FocusSignal::Withdrawn` instead of the terminal
`Invalidated` (`src/ecs/focus.rs` `withdraw`;
`src/ecs/triggers.rs`). The point of that split is that the activation record
survives, so a later automatic restoration of the same window is still allowed.

**Mock proves.** Transcribed from the script: the `Withdrawn`/`Invalidated`
split itself, as unit-level behaviour. The surviving activation record is
asserted in-crate (e.g. `src/ecs/focus.rs` 的测试
`withdrawing_keeps_a_confirmed_activation_restorable`).

**Mock cannot.** Whether the record surviving in the daemon actually produces a
restored, focused window after a real minimize → Dock-restore → Space round
trip. That needs the real Dock, the real Spaces and the real focus owner.

**On device.**

- Operator does, in order, by hand: make the target window focused and visible
  on its Space; minimize it (Cmd-M); restore it from the Dock; switch to another
  Space and back.
- **FAIL** — `state.minimized` is still `true` (the round trip did not
  complete), or the focused window is not the restored one.
- **NOT COVERED** — the focus read failed; rerun on a quiet desktop. Also NOT
  COVERED when no window is named and no user Space owns a tracked window, or
  when a named window's Space cannot be derived and no `SPOOL_TARGET_SPACE` was
  given.
- **PASS** — the window is not minimized and the natively read focused window is
  the restored window.
- This check accepts a Space that is **shown** (unlike checks 1–2): the round
  trip starts on a window the operator can see. With no window named it picks a
  shown user Space that owns a tracked window, so it is unaffected when every
  hidden Space is empty.
- The script prints `state.minimized` from `window inspect <id> --show state`
  (the `state` group carries it; `state.minimized` is not a selectable leaf).
- **Mirror case worth recording:** the same sequence but with the *other* window
  in that Space being the one the Space remembers — there the expected result is
  that the remembered window wins.

## Check 5 — a dropped automatic restoration is logged

Script section: `check_5`.

**Tested.** The gatekeeper that refuses an automatic restoration this instance
already settled now emits

```
dropped an automatic focus restoration this instance already settled
```

at `DEBUG` on target `spool::focus_diagnostics`
(`src/ecs/focus.rs` `focus_window_trigger`). Before this change the only diagnostic signature for a
focus bounce was `restoring the Space's previous focus`, printed by the caller
(emitted at `src/ecs/workspace.rs` `restore_focus_on_space_activation`) even when the restoration was then
dropped.

**Mock proves.** Transcribed from the script: this is a two-part question, and
the parts answer differently.

- **(a) is the record emitted at all** — read from the daemon's log.
- **(b) is it reachable from the CLI** — the script states it is **NOT**. It
  says this was verified against the running build: `session inspect` builds a
  `focus` object, but no `--show` selection accepts it. (Re-confirmed while
  writing this document: `focus`, `activation`, `focus.activation` and
  `focus.activation.outcome` are all rejected as invalid selections.) The log
  is currently the only way to observe a settled or blocked request.

**Mock cannot.** Whether the emission is reachable in a real daemon run. The
script notes the firing condition came from policy analysis, not from a live
observation: the target must already hold a **settled (non-`Confirmed`)
activation record** for the same entity, incarnation and Space. Reaching that
state by hand is not reliable, so the practical procedure is to run the trigger
sequence and then search the log for the record.

**On device.**

- The script searches a log: `SPOOL_PROBE_LOG` if set, otherwise
  `spool service logs -n 5000`.
- **NOT COVERED** — there is no log to search, or the record was not observed.
  The script is explicit that **zero hits is not a failure by itself**: this
  record is `DEBUG`, so a daemon started by the installed launch agent cannot
  emit it. It even says so of this machine's installed plist — "Verified against
  the installed plist on this machine: RUST_LOG is 'info', so a service-started
  daemon CANNOT emit this DEBUG record." (Independently re-confirmed while
  writing this document; see [Status](#status-and-what-is-verified).)
- Before reading anything into a miss, check the running daemon's filter:
  `ps eww -p $(pgrep -f 'spool service run' | head -1) | tr ' ' '\n' | grep RUST_LOG`.
  If the filter is `info`, rerun under option B and search again.
- **PASS** — at least one occurrence was found; the script then prints the last
  five matching lines.
- The script also counts occurrences of `restoring the Space's previous focus`.
  Both appearing **together** is the pair the change was made to disambiguate —
  the second is the caller's announcement, printed whether or not the
  restoration lands.

## Grammar table (subcommands used, and where they are defined)

The script's header states that every `spool` subcommand it uses was checked
against the repository's own grammar, and that this document records the file and
symbol for each. Re-checked by reading the parser while writing this document:

| Invocation | Grammar site |
|---|---|
| `window list` / `window inspect <id>` | `src/cli.rs` `inventory`、`command()` |
| `window move <direction>` | `src/cli.rs` `command()` 的 `move` 子命令；方向名 `crates/shared_types/src/commands.rs` `Direction::parse`；动作令牌 `crates/shared_types/src/argv.rs` `parse_window_action` |
| `window center` | `src/cli.rs` `command()` 的 `center` 子命令；`crates/shared_types/src/argv.rs` `parse_window_action` |
| `window snap` | `src/cli.rs` `command()` 的 `snap` 子命令；`crates/shared_types/src/argv.rs` `parse_window_action` |
| `window toggle floating` | `src/cli.rs` `command()` 的 `toggle floating` 子命令；`crates/shared_types/src/argv.rs` `parse_operation` |
| `space list` / `space inspect <id>` (positional id) | `src/cli.rs` `command()` 的 `space` 子命令 + `inventory` |
| `session inspect --source native --show active` | `src/cli.rs` `command()` 的 `session` 子命令；`--show`/`--source` 在 `read`；`active` 在 `crates/shared_types/src/inspection.rs` `Selection::defaults` |
| `service logs -n <n>` | `src/cli.rs` `command()` 的 `service` 子命令；`src/logs.rs` `LogArgs`（`-n`/`--tail`） |
| `--json` on every control call | `src/cli.rs` `control` |
| `--show` leaves: `layout.space_id`, `geometry`, `state` | valid leaves `crates/shared_types/src/inspection.rs` `Selection::valid_path`；Spool 窗口默认值 `Selection::defaults` |
| native leaves `ax.AXPosition`, `ax.AXSize` | defaults for `(Window, Native)` `crates/shared_types/src/inspection.rs` `Selection::defaults`；校验 `Selection::valid_path` |

## Defects found while writing this document

These are things the **script** got wrong, not the product. They were found by
running read-only commands and by reading the parser; no check was executed.

**Status: D1–D15 are all fixed in the script.** D1–D7 were found while first
writing this document; D8–D11 were found by the operator running the probe on a
real desktop with three Spaces, two of them empty of tracked windows; D12–D15
were found from the same real-desktop inspection (the target window is already
floating, has a suspended frame commit, sits on a fullscreen Space, and the
hidden Space holds no window at all). The
"Finding" column describes the script **as it was**, before the fix — the
script no longer behaves as described. 以下引用一律给符号，不给行号。

| # | Where (pre-fix) | Finding (pre-fix) |
|---|---|---|
| D1 | `check_3` 的 inspect 命令 | It printed `spool window inspect "$window" --show layout.space_id,state.focused`. `state.focused` is **not** a valid selection and the CLI exits 2 with `unsupported selection 'state.focused' for Spool Window`. The field does exist in the `state` group (`crates/shared_types/src/state.rs` `WindowState`), so the intended command is `--show layout.space_id,state`. As written this command **aborted the whole script** under `set -euo pipefail`, because it went through the `spool()` wrapper (whose pipeline status is the CLI's), not through `collect()`. |
| D2 | closing text | The closing advice said "To undo a move: `spool window move back` with the opposite direction." There is no `back` direction; `spool window move back` fails with `error: unhandled direction 'back'` (exit 2). The parser accepts `north`, `south`, `west`, `east`, `first`, `last` (`crates/shared_types/src/commands.rs` `Direction::parse`). The undo is `window move <opposite>`, e.g. `west` after `east`. |
| D3 | header vs. `check_1`/`check_2` | The header said it "prints the exact command for every desktop-mutating step so the operator runs it deliberately". In fact the script **runs two mutating commands itself** (`window move east` in check 1, `window center` in check 2), each behind a `confirm` prompt. Both are human-gated, but the description was inaccurate. |
| D4 | closing text | "Nothing was changed by this script except the window moves you performed by hand" — the same discrepancy as D3, inverted: it omitted the two commands the script ran. |
| D5 | `usage()` | `usage()` printed `sed -n '2,30p'`, but the header block was longer than that range, so `--help` cut off its last line. |
| D6 | header 的 `SPOOL` 赋值 | `SPOOL=${SPOOL:-"$SPOOL_BIN"}` was assigned but never used; every call went through `$SPOOL_BIN`. |
| D7 | `confirm` | `read -r _` returns non-zero on EOF; under `set -e` a terminal reaching EOF without a newline aborted the script. Same abort class as D1. |
| D8 | `check_1` 的目标解析 | **The most consequential.** `SPOOL_TARGET_WINDOW` was applied **after** the "the Space has no window" guard, so the documented override could not rescue that `NOT COVERED` — the guard returned first. Dead code, and the reason a real user could not run check 1 at all. Verified against a stub CLI reproducing the operator's desktop: with `SPOOL_TARGET_WINDOW=86422` set, check 1 still printed `NOT COVERED: Space 3 has no tracked window to target`. **Only check_1 had this ordering defect.** `check_2`、`check_3` 与 `check_4` all applied the override *before* their guards and were reachable; they have since been unified onto the same resolver for a different reason (D9/D10), not because they were broken. |
| D9 | `check_1`/`check_2`/`check_3`/`check_4` | Each check independently ran `hidden_space_candidates \| head -1` to choose a Space, then separately resolved a window. Once the operator names a window, the two picks are unrelated — so the guidance contradicted itself: check 3 would tell the operator to "switch to Space 3 and click window 86422" when that window is on Space 16 (a fullscreen Space). A window on a fullscreen Space can never be found by the user-Space default, so the guidance was unfollowable rather than merely wrong. |
| D10 | `check_1`, `check_2`, `check_3` printing | The script printed a bare "Space $space", where `$space` is Spool's Space **id**. On this desktop id 3 is the **2nd** Space in the Bar and the 3rd is a fullscreen Space with id 16 — so "Space 3" reads naturally as "the third Space". This naming is what led the operator to believe a window was on the wrong Space. |
| D11 | `window_space()` | Returned `layout.space_id` verbatim, but that field is **tagged**: a recorded Space is a number, an unrecorded one is an object such as `{"status":"not_recorded"}` (`crates/shared_types/src/state.rs`). The object is non-empty text, so `[ -z "$space" ]` did not catch it and the multi-line blob would be treated as a Space id — every comparison against it silently false. Found while fixing D8/D9 and confirmed against the live CLI. |
| D12 | `check_1`, floating precondition | **Would have changed the operator's desktop into the opposite of what the check needs.** It told the operator to run `spool window toggle floating --window <id>` unconditionally. `toggle` is a **switch, not a setter** (`crates/shared_types/src/argv.rs` `parse_operation`, `["toggle", "floating"]`; there is no `floating on/off` form — confirmed against `spool window --help`). The operator's window 86422 is already floating (`state.floating: true`, and it is the only floating window on the machine), so following the instruction would have made it **tiled**, which is exactly the state check 1 must not test. |
| D13 | `check_1`, `check_2` confound | Neither check surfaced `state.blockers`. Window 86422 has `state.blockers.commit_suspended: true`. While frame commits are suspended, a geometry write is not applied even though admission was granted and the command returned `accepted` — so the check can FAIL for a reason that has nothing to do with the admission predicate, and the record would attribute it to the wrong cause. |
| D14 | `check_1`, `check_2` admission handling | **The worst class: an unrelated cause read as the conclusion under test.** Both checks treated any `status == "rejected"` as `FAIL`, "so the widened predicate did not admit it". But `check_admitted` discarded the receipt's `code` (`crates/shared_types/src/wire.rs` `AdmissionReceipt`). The operator's only floating window lives on Space 16, `kind: fullscreen`, and `Admission::window_space` refuses a fullscreen Space outright (`src/commands/admission.rs` `Admission::window_space`, `Rejection::FullscreenSpace` → `"fullscreen_space"`) before it ever consults visibility. So the command returns `rejected`/`fullscreen_space`, and the check reported **FAIL: the widened predicate did not admit it** — a statement about the predicate, manufactured from a rejection that had nothing to do with it. The correct reading is `NOT COVERED` with the target named as the problem. |
| D15 | `check_3` (mode), selftest WARN | `check_3` called `resolve_target` with no argument, i.e. `hidden` mode, while `check_4` called `resolve_target any`. **The selftest's WARN text claimed both were unaffected by an empty hidden Space** ("Checks 3-4 are unaffected: they accept a shown Space and will pick one of those by default"). That was false for `check_3`: on this desktop `hidden_space_candidates` yields only Space 3, which owns no tracked window (`space inspect 3` → `windows: []`), so `check_3` ended at `NOT COVERED` **permanently** — on the very desktop it was written for, and for the check that exercises the `requested_in_space` narrowing this work is about. The mode was simply wrong: nothing in the predicate depends on Space visibility. |

Consequences for a run, and their fixes:

| Class | Items | Why it mattered | Fix |
|---|---|---|---|
| Permanently unrunnable check | D15 | The check covering this work's central change (`requested_in_space`) could not run at all on the target desktop, and the selftest said the opposite — so the operator would have concluded the desktop was at fault | `check_3` now uses `resolve_target any`, matching `check_4`: visibility is not part of what it tests (`src/ecs/focus.rs` `requested_in_space`; `src/ecs/workspace.rs` `restore_focus_on_space_activation` conditions on the window's visibility, not the Space's). Its manual steps were rewritten to be unambiguous when the named Space is already the visible one, and the selftest WARN now names only checks 1–2 as affected |
| Inverted verdict | D14 | The single most damaging failure mode: a rejection caused by the target's Space kind was reported as evidence that the widened admission predicate does not work. That inverts the finding — the worst thing a probe can do | `check_admitted` now reports `accepted` / `rejected:<code>` / `rejected:none` / `unknown:<raw>`; `classify_rejection` routes `fullscreen_space` to `NOT COVERED`, other codes to `FAIL` **with the code printed**, and an unusable receipt to `NOT COVERED` with the raw reply. Target selection additionally refuses a fullscreen Space up front (`resolve_target`, `hidden` mode only), so the common case never reaches the command at all |
| Desktop-damaging | D12 | Running the advised command would have flipped the operator's only floating window to tiled — the opposite precondition, and a real change to their desktop | Read `state.floating` first; ask for the toggle only when it is `false`; when it is already `true`, say so and explicitly warn against running the toggle. Then **read it back** and `NOT COVERED` unless `true` |
| Misattributed verdict | D13 | A FAIL could come from a suspended frame commit rather than from admission, and be recorded as evidence about the predicate | `report_blockers` prints the `state` group (including all blockers) before the comparison and attributes `commit_suspended` to native fullscreen; `report_settability` prints `AXPosition`/`AXSize` settability as a third independent obstacle |
| Blocking | D1, D8, D11 | Aborted the script outright (D1), or made the documented override unable to rescue a `NOT COVERED` (D8), or corrupted the Space value being compared (D11) | `--show layout.space_id,state`; a single `resolve_target` that takes the named window as authoritative; a `window_space` that rejects non-numeric tagged writers |
| Misleading | D9, D10 | Guidance named a Space the target window was not on; bare "Space N" conflated id with Bar position | `describe_space` prints `Space id 3 (2nd in the Bar, a user Space, hidden)` everywhere; an unverifiable pairing is reported and confirmed, never assumed |
| Cosmetic / latent | D2, D3, D4, D5, D6, D7 | Wrong undo advice (D2) was the one a user could actually trip over; the rest were description drift or latent aborts | Corrected text; `usage()` now derives its range; EOF in `confirm` is tolerated |

### Known remaining rough edges (not fixed)

- `near()` and `frame_of()` are defined but never called. Dead code that
  predates this work; left alone rather than deleted, because removing
  something the probe author may have intended for a later check is not a
  documentation task.
- **A floating window appears under no Space in `space list`.** This is the
  mechanism behind a Space reading `window_count: 0` while holding the window
  under test, and it is worth stating exactly, because the obvious guess
  ("Spool did not record its Space") is not the cause:

  - `space list` derives each Space's `windows` array by keeping the windows
    whose computed `layout.space_id` equals that Space
    (`src/inspection/spool.rs` `Projection::space_rows`).
  - That `space_id` is the id of the **one** strip containing the window; when
    no strip contains it, it falls back to the window's remembered
    `PreviousTiledStrip` (`src/inspection/spool.rs` `Projection::window_rows`).
  - A floating window is removed from its strip the moment it floats
    (`src/ecs/triggers.rs` `window_floating_trigger` — the
    `On<Add, Floating>` observer, which drops strip membership before anything
    below it can return early).

  So a floating window has no strip and is normally counted under no Space,
  **regardless of whether its Space was recorded**. It is the floating flag,
  not a missing record, that makes it uncountable — which is also why the same
  window can answer `not_recorded` to `layout.space_id`. A window that still
  carries a `PreviousTiledStrip` falls back to that remembered Space and so can
  still be counted, so `0` is not a reliable statement about float either. Do
  not read `0` as "that Space is empty", and do not read it as "the record is
  missing". The selftest states this; nothing in the script can compute a truer
  count today.

## Status, and what is verified

**Nothing in this document is a product verification result. None of the five
checks has been executed on a desktop.** No window was moved, no Space was
switched, no window was minimized, no daemon was restarted, and no check admitted
a mutating command against the real desktop.

What *was* verified — read-only, or against a fake CLI, and no desktop change:

- **The script's control flow, end to end, against a stub CLI.** A fake
  `SPOOL_BIN` was written that reports the three-Space desktop above (id 1 shown
  with windows; ids 3 and 16 hidden and empty; window 86422 floating with
  `space_id: not_recorded` and `commit_suspended: true`) and canned geometry.
  Against it:

  - **D8.** With `SPOOL_TARGET_WINDOW=86422`, check 1 **before the fix** printed
    `NOT COVERED: Space 3 has no tracked window to target`; **after the fix**
    that verdict is gone and the check proceeds to the target-assertion step.
  - **D12.** Before the fix, a **tiled** window was never checked: check 1 told
    the operator to toggle it and went straight on to `>>> PASS`. After the fix
    the same window reads `state.floating: false`, and because the step was not
    actually performed the check ends at
    `>>> NOT COVERED: window 86837 is not floating (state.floating=false) ...`.
    With a floating window the fixed script instead prints "Already floating —
    no command needed. Do NOT run 'toggle floating' on it", then reads the state
    back as `true` and continues. So the old code could return PASS from a
    window that was never floating, which is the defect; the new code cannot.
  - **D13.** With 86422 as the target, both checks 1 and 2 now print the `state`
    group, the `CONFOUND: state.blockers.commit_suspended is TRUE` notice
    attributed to native fullscreen, and the AX settability line; before the fix
    nothing about blockers or settability was printed.
  - **D14.** The stub's `window move`/`window center` returns
    `status: rejected` with `code: fullscreen_space` for the fullscreen target,
    as the real daemon does. **Before the fix** check 1 printed
    `Admission status: rejected` and then
    `>>> FAIL: the edit was refused, so the widened predicate did not admit it`
    — an inverted finding. **After the fix** the same command produces
    `>>> NOT COVERED: admission rejected this edit for a reason unrelated to the
    predicate under test: the target is on a fullscreen Space ...`. With a
    non-fullscreen Space named (so the up-front guard passes) the code is still
    read: e.g. `rejected:topology_unresolved` → `FAIL` with the code printed, and a
    receipt carrying no code → the raw reply plus `NOT COVERED`.
  - **The fullscreen target guard.** With `SPOOL_TARGET_SPACE=16` the script now
    stops before the command at all: `>>> NOT COVERED: Space id 16 is a
    fullscreen Space, which admission refuses before considering visibility, so
    it cannot exercise this check; pick a window on a hidden user Space`.

  - **D15.** On the stub's desktop (Space 1 shown and holding windows; Space 3
    hidden and empty; Space 16 hidden, fullscreen, empty) check 3 **before the
    fix** ended at
    `>>> NOT COVERED: no hidden user Space owns a window Spool tracks, and no
    window was named ...` — permanently unrunnable, and it is the check covering
    `requested_in_space`. **After the fix** the same invocation selects
    `Target window : 86837` on
    `Target Space : Space id 1 (1st in the Bar, a user Space, shown)` and runs
    through to a verdict. The real desktop agrees: check 3 now picks
    `Target window : 91243` on `Space id 1` and reaches its focus comparison.

  All five checks run to a verdict against the stub, and each guard path was
  exercised: a named window with no derivable Space (`NOT COVERED`, with the
  Space list printed for the operator to choose from), a named window on a shown
  Space (refused by checks 1–2, accepted by checks 3–4), a tiled window whose
  toggle was and was not performed, and no window named at all for both `hidden`
  and `any` modes. Every mutating command went to the stub, never the real
  desktop: in the full five-check run the only two such calls were
  `window move east --window 86422` (check 1) and
  `window center --window 86422` (check 2).
- The script's `--list` was run; it printed the five-item plan and exited 0.
- The script's `--selftest` was run against both the stub and the real desktop.
  It changed nothing. On the real desktop it now prints every hidden Space with
  its kind — `Space id 3 (2nd in the Bar, a user Space, hidden)` and
  `Space id 16 (3rd in the Bar, a fullscreen Space, hidden)` — states that
  checks 1 and 2 have no default target because they require a *hidden* Space,
  and explains that checks 1–2 cannot use a fullscreen Space at all (admission
  refuses it before considering visibility), so naming one only yields
  `NOT COVERED`. It also states that **checks 3 and 4 are unaffected** because
  both use `any` mode. Before the D11 fix it said only
  `WARN Space 3 has no tracked window`, and before D15 it claimed checks 3–4
  were unaffected while `check_3` was in fact unrunnable — both are what sent the
  operator looking for a window to put on Space 3.
- The CLI grammar cited in the table above was re-verified by reading
  `src/cli.rs`, `crates/shared_types/src/argv.rs`,
  `crates/shared_types/src/commands.rs` and
  `crates/shared_types/src/inspection.rs`, and by read-only invocations. Every
  `--show` selection the script uses (`layout.space_id`, `geometry`, `state`,
  `ax.AXPosition`, `ax.AXSize`, `active`) validates.
- The operator's three-Space layout was confirmed against the live CLI:
  `space inspect 3` and `space inspect 16` both report an empty `windows` array,
  and `space inspect` nests its fields under `identity`/`state` while
  `space list` is flat — so the two are not interchangeable, and a Space's
  window count cannot be obtained from `space inspect`.
- The installed launch agent's filter was re-read: `RUST_LOG` is `info`
  (`~/Library/LaunchAgents/com.wxxxcxx.spool.plist`), matching check 5's note
  that a service-started daemon cannot emit the `DEBUG` record. Check 5 will
  therefore report `NOT COVERED` unless the daemon is run in the foreground
  with the filter.
- The window-management live test
  ([`docs/reviews/window-management-live-test-2026-09-19.md`](../../window-management-live-test-2026-09-19.md))
  and the hidden-Space native write test
  ([`docs/reviews/hidden-space-layout-native-write-test-2026-09-20.md`](../../hidden-space-layout-native-write-test-2026-09-20.md))
  were consulted for prior coverage. The latter documents a successful hidden
  AX position/size write to an owned Ghostty window whose reference was
  **retained from before the Space switch**; it does not exercise Spool's
  admission path, and it records that re-enumeration did not resolve the hidden
  window while hidden. [INFERENCE] That documented case is consistent with
  check 1's statement that "the earlier native probe only covered a tiled
  window" — the write-test document names neither tiled nor floating, so the
  window's layout role is not stated there. The consequence that matters is
  stated in the script and holds either way: check 1's `native_frame` read
  re-enumerates via `window inspect <id> --source native`, which is exactly the
  route the earlier probe could not use for a hidden window, so `NOT COVERED`
  there is an expected possible outcome, not a script failure.

**Not verified:** every verdict the script can produce on a real desktop. The
stub proves the control flow reaches the right branches with the right inputs; it
cannot show that macOS accepts a hidden-Space write, that focus returns, or that
the debug record is emitted. Those remain exactly what the five checks exist to
find out, and none of them has been run.

## After a run

Record, per check, the verdict and the raw reads that produced it. A
`NOT COVERED` result is a real result: it means this instrument cannot settle
the question at that moment. Raw reads and the full command transcript are left
in `$SPOOL_PROBE_OUT`.
