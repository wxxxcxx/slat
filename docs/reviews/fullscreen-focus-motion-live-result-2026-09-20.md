# Live acceptance: fullscreen focus continuity + motion — result

Date: 2026-09-20
Dispatch: `ctx_db6350ee6779`, task `task_2fb5f4b1f5a6`
Grant: `msg_add129d29300` — desktop slot + approved build
`b47a1e6a27179ff75bbf8abf37bcfbae52920a33db352d2e18530344c48b216d`, inode
99891156, restart with trace filter authorized.
Evidence: [docs/reviews/evidence/fullscreen-focus-motion-live-2026-09-20/](evidence/fullscreen-focus-motion-live-2026-09-20/)

## Verdict per clause

| Clause | Verdict |
|---|---|
| Running binary is the approved build | **pass** |
| Native fullscreen entry reconciles (Space created, member moved) | **pass** (2 rounds) |
| Native fullscreen exit reconciles (Space retired, member returned once) | **pass** (2 rounds) |
| Same native WID/PID, single observed membership | **pass**; native incarnation not independently exposed here |
| **Global focus stays on the restored window in sampled observations** | **pass** (round 2 covers entry/exit; 10660 samples, 0 unknown) |
| Stale source-Space restoration does not steal focus | **pass** (0 restoration attempts in trace) |
| **Motion continuity (intermediate frames after exit)** | **unverified** — fixture limited |
| Layout/width equivalence to a fresh window | not established by this run; see coordinator scope limits |

## Running binary — pass

The superseded-build defect found during preparation was resolved by the
authorized restart. Post-restart `lsof` `txt` entry for the daemon:

| Reading | Value |
|---|---|
| mapped inode | **99891156** |
| disk inode | **99891156** |
| sha256 (running == disk) | `b47a1e6a…b216d` |
| `running_matches_disk` | **true** |

Pre-restart the daemon had mapped inode 99755845 against disk 99763326 — the
granted hash was not what was executing. The trace filter was confirmed live
before sampling (`presenting window frame` TRACE and `focus_diagnostics` DEBUG
lines observed).

## Round trips

Two owned Ghostty fixtures (`/tmp/spool-fslive/cfg-test`, `cfg-sibling`), each
ownership-proved by its private config path in `ps eww`. The sibling supplied a
differing source-Space focus history; no user window was directly manipulated
or closed by the test driver. Normal Spool reflow may move other windows.
Entry/exit driven only by the real `Ctrl+Cmd+F` shortcut.

| | Round 1 | Round 2 |
|---|---|---|
| samples / span | 5833 / 25.00 s @ 233 Hz | 10660 / 45.00 s @ 237 Hz |
| entry | Space 839 created, `kind=fullscreen`, `visible=true`, 1 window | Space 844 created likewise |
| exit | Space 839 retired, member back on Space 1 | Space 844 retired, member back on Space 1 |
| identity | 78341 / pid 18508 unchanged | same |
| membership | exactly one strip | exactly one strip |
| `commit_suspended` | true on entry, released on exit | same |
| **global focus target** | `(18508, 78341)` only | `(18508, 78341)` only |
| unknown global-focus samples | **0** | **0** |
| samples focused elsewhere | **0** | **0** |

## Global focus — pass

Across **16493 samples**, the systemwide
focused application was always pid 18508 and the global focused window was
always native CG id 78341 — the restored window — with **zero** unknown readings
and **zero** samples where global focus was any other window. Only round 2
covers the complete entry/exit: its 10660 samples have a maximum interval of
70.080 ms. A transient entirely inside a sampling gap is not excluded.

This is the scope correction that mattered: fixture-local
`AXFocusedWindow` was separately verified to be unreliable as global evidence —
sampling an *inactive* Ghostty returned its own window `74441` while the
systemwide read correctly returned `70657`. The live run therefore rests on the
systemwide values, not the local ones.

Trace corroboration: `grep "restoring the Space's previous focus"` over the
daemon log returns **0** occurrences — no stale source-Space restoration was
even attempted during either round.

## Motion continuity — UNVERIFIED (fixture limited)

Honest statement: **this run does not establish motion continuity**, and the
earlier reading that suggested it was wrong.

- The first intermediate movement I flagged at 05:17:13 was **before entry**,
  not after exit (root's correction — confirmed). It is entry-side noise, not
  the restored-window transition.
- Round 1 was doubly invalid: the fixture was already full-width (1912) before
  entry, so the restored frame (8,38,1904,1032) sat within ~8px of the layout
  target (4,34,1912,1040) — one corner sub-threshold; and the sampler ended
  before the exit.
- Round 2 fixed coverage (45 s spanning both events) and used a half-display
  fixture (956 requested). The restored frame after exit was
  `(86,38,948,1032)` and the post-exit desired/observed settled at
  `(82,34,956,1040)` — still only a few pixels apart per corner.
- The decisive check: **zero post-exit `frame_commit` records for window 78341**
  in the round-2 trace slice (all 166 commits belonged to other windows).
  Earlier pre-entry commits exist in the full daemon log. Spool issued
  no post-exit layout write to this window, so there is no Spool-driven motion to
  observe and therefore nothing against which to judge intermediate frames.

So the exit transition produced no distinguishable restored-vs-target delta for
this fixture. Under the task rules this is **insufficient motion fixture**, not
a pass and not a product defect. Motion continuity remains unverified and, per
root, no third run was made.

## Method notes worth carrying forward

- **Probe-specific correlation, not an established OS requirement.** Systemwide focus returned `-25204`
  (`kAXErrorCannotComplete`) on 100 % of samples whenever the per-sample CG
  window-list read was skipped (2/10/60/240 Hz all failed) and 0 % when it ran.
  The CG read is now unconditional in this probe. These observations do not
  establish causality or a general prerequisite for systemwide AX reads.
- **AX identity is native, not geometric.** `_AXUIElementGetWindow` binds an AX
  window to its CG id; failures are reported unknown, never inferred from
  geometry.
- **A missing reading is not a fact.** Missing surface, failed focus read and
  unbound native id are all emitted as unknown/unobserved and never counted as
  "absent" or "unchanged".

## Fixture hygiene

Both owned fixtures closed via their own window close, then their processes
terminated by their own pid (config-matched). Final state: `owned_ghostty_pids()`
returns `[]`, and the operator window inventory is **byte-identical** before and
after the run. No blanket kill; no direct manipulation of user windows.

No runtime source was modified by this dispatch.
