# Ordinary window placement: order, focus and motion

User decision: keep ordinary new-window placement on native fullscreen exit.
Do not restore the old column/stack/index/width snapshot. The user additionally
reports wrong focus after fullscreen exit and a hard jump following macOS
restoring the frame. Latest clarification supersedes the intermediate append
request: insertion after the current focus is acceptable; preserve that policy.

## Required behavior

1. Preserve ordinary focus-anchored insertion and explicit insertion overrides.
   The returning fullscreen entity uses this same path. Do not change the global
   insertion default to append. Preserve background-Space ownership guards.
2. At native fullscreen-to-windowed restoration, focus belongs to the restored
   window. This is continuity of the current focus state across the transition,
   not a late focus switch attached to layout insertion completion. Observe the
   real native focus, preserve/derive the corresponding intent and projection, and
   prevent stale source-Space focus restoration from selecting another window.
   Never fabricate native confirmation. Preserve dont_focus for ordinary creation
   and do not pull an invisible Space into view or override a newer explicit user
   focus operation during delayed admission. Trace actual native focus separately
   from Spool markers/requests to prove where the discontinuity occurs.
3. Animation is automatically derived from state, not an imperative fullscreen
   exit action. Fullscreen exit changes native observation and ordinary layout
   membership only; layout projects DesiredWindowFrame, and the existing generic
   presentation/reconciliation systems derive the transition from current native
   observation/presented state to that desired state. Diagnose incorrect state,
   ordering or an unintended snap path. Do not add a fullscreen animation trigger,
   explicit per-exit tween, coordinate trajectory, custom duration or sequence of
   movement commands. Shared presentation synchronization may be fixed if proven
   necessary, with tests at that shared seam. With animation enabled, no first
   write to the final target followed by cosmetic animation; no stale fullscreen
   frame as origin. Preserve native transition/write guards and configured
   disabled-animation behavior. No heuristic delays or extra identity predicates;
   paired Space handover remains the only cross-surface rule.

## Implementation ownership and method

OMP owns runtime implementation/tests. Coordinator owns specification/review.
Baseline: /tmp/spool-admission-motion-baseline/files. Preserve all earlier dirty
work. Read AGENTS, CONTEXT, ADR 0006/0012 and previous fullscreen acceptance report.
Existing callsites: triggers::apply_window_positions uses focus-anchored insertion
by default and synthesizes WindowFocused; commit_default_frame refreshes presented
geometry; window_frame owns motion; workspace::readmit_fullscreen_window re-arms
ordinary defaults. These are investigation pointers, not a presumed focus/motion
root cause. Use actual-callsite red regressions and native evidence before fixing.

## Evidence and acceptance

- Preserve existing focus-anchored placement and explicit override regressions.
  Remove only new task-owned tests demanding default tail placement.
- Store original Entity/incarnation across entry/exit; assert uniqueness and
  idempotence. Explicit default width must match a fresh-window control, old custom
  width/stack must not return, and unrelated siblings retain intent.
- Focus test drives actual native observation/request reconciliation across exit,
  not just a marker or a late new-window request. Confirm the restored window owns
  focus while layout admission is delayed and after it completes, without a stale
  Space activation stealing focus. Exercise newer user intent safeguards.
- Motion test records first and subsequent native frame write attempts from a
  distinct restored start to a distinct target: intermediate frames precede final
  convergence. Assert no writes while native fullscreen/unknown state blocks them.
- Run fmt, workspace tests, clippy and build after focused iteration. No serial
  suite, cargo clean, commits or merges. Keep raw red/green output.
- Bounded live check on owned Ghostty fixture: fullscreen entry/exit with
  distinguishable start/target and a different source-Space focus history. Capture native focus,
  order and time-series frames, raw Space entry/exit observations and running build
  hash/inode. Ensure first write and intermediate motion are observable; final
  screenshots or final geometry alone cannot prove no jump. At most two valid
  fullscreen attempts unless a new fix justifies another. Clean only owned fixtures.
- Report verified/unverified separately in
  docs/reviews/window-admission-order-focus-motion-result-2026-09-20.md. Do not infer
  Entity/incarnation from WID/PID or claim intent assertions that do not exist.

At red-test checkpoint report exact failures and ranked falsifiable focus/motion
hypotheses; proceed within this design without asking permission for routine fixes.
If the issue needs a materially different architecture, report evidence to the
coordinator first. Send completion with --type worker_done and --outcome, using
the new dispatch preamble; previous lifecycle IDs are already settled.
