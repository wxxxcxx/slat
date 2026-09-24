# Native tab live verification — 2026-09-20

> **Historical failure record — superseded for the tested scenarios.** The verdict below belongs to this report's binary and capture. Subsequent fixes and [final presentation acceptance](native-tab-presentation-acceptance-2026-09-20.md) cover Finder/Ghostty switching and close behavior. Preserve the failure evidence; do not treat it as the current candidate's verdict. See the final report for untested boundaries.

## Verdict

**Not fixed. The earlier Ghostty pass verdict is withdrawn.** The operator
reported Ghostty layout corruption that the limited settled-state checks missed.
Finder also loses column identity and reseeds width on closing back to one tab.
The five Ghostty cycles below establish only those sampled invariants, not
correct overall layout or visual transitions.

## Build and scope

- Checkout: `f657562` plus the existing uncommitted changes. No runtime source was
  edited during this verification.
- `cargo build -p spool`: passed, existing build current.
- Binary SHA-256: `95f368236d54f5a7f1a13473ab2bd79487a50240e9fd3b2c1c60f4222786b052`.
- No Spool daemon was initially running. Started this checkout with
  `./target/debug/spool service run` (PID 9982); left it running for follow-up.
- Test time: 2026-09-20 approximately 01:01–01:07 Asia/Shanghai.
- Dedicated Ghostty process PID 10411 and a newly created Finder window 74337;
  existing user windows/tabs were not closed. Both test fixtures were closed
  afterward and original Space 736 was requested again.
- Native UI observed/operated through `orca computer`; daemon observed using
  `spool window list --pid ... --json` and
  `spool space layout inspect --space 1 --json`.

## Ghostty

The disposable instance restored five tabs. Closing to one changed native IDs
`74180 → 74179 → 74176 → 74178 → 74177` while retaining column 7.

Five successive single→two→single cycles created IDs
`74308, 74314, 74318, 74322, 74326`, returning to `74177` on close.
All settled samples retained **one entry, column ID 7, ordinal 7, width intent
926**, and seven total columns. Samples were taken approximately 0.7 seconds
after each action; they do not rule out shorter visual transients.

A genuine Cmd+N created a second entry (`74335`) and separate column 13 while
retaining the original column 7. No false merge in this negative control.

Six attempted shortcut switches did not change the selected native ID, so they
are **not counted as switch coverage**. A subsequent semantic AXPress selected
the other tab; the later layout showed `74177` still in column 7.

On collapsing the initial tab bar, a query temporarily returned partial data
without Space/display information, then recovered. No sustained extra column
was observed in this case.

## Finder — failed twice

Fixture: a fresh window on `/tmp/spool-native-tab-check`; original user Finder
window `71334` excluded from test assertions. Cmd+T adds a native tab; Cmd+W
closes the newly selected tab. Explicit focus was needed between some actions.

| Step | Native ID | Column ID | Width intent |
| --- | ---: | ---: | ---: |
| Initial add | 74341 | 14 | 928 |
| Close | 74337 | 14 | 928 |
| Add again | 74345 | 14 | 928 |
| **Close — failure 1** | **74337** | **17** | **936** |
| Add | 74349 | 17 | 936 |
| Close | 74337 | 17 | 936 |
| Add | 74353 | 17 | 936 |
| **Close — failure 2** | **74337** | **20** | **944** |

The same original native window returns, but its column identity is replaced
and width increases by 8 points. There remains one fixture entry at the sampled
settled state; counting entries alone would incorrectly pass this case.
The harness asserted the original column ID and failed on the first loss.
A subsequent two-cycle observation reproduced the loss once more.
Root cause is not established by this verification.

## Automated evidence and limits

`cargo test -p spool a_tab_bar_destroyed_then_rebuilt_does_not_add_a_column -- --include-ignored`
passed: 1 passed, 0 failed. That passing mock test does not cover the observed
Finder failure. No runtime changes were made, so the full suite and Clippy were
not rerun for this documentation-only verification.

No systematic Space-switch, fullscreen, merge/detach, Safari or Terminal
acceptance was performed. No claim of flicker-free animation is made.

Sanitized state samples: [samples.json](evidence/native-tabs-2026-09-20/samples.json).
Raw local probe material remains in `/tmp/spool-native-tab-check`; shortcut
attempts named `switch1` through `switch6` are ineffective inputs, not passes.

This report supersedes any broad reading of the earlier Ghostty-only success
in [the handover research](../research/space-handover-signal-2026-09-19.md).

## Correction after operator feedback

Read-only follow-up found Ghostty PID 22997 represented on Space 1 by:

- window 73459, column 1, available;
- window 74441, column 22, unavailable, ordinal 2;
- window 74437, column 21, unavailable, ordinal 3.

The two additional retained columns precede other applications in the strip.
This is concrete state requiring investigation; the prior disposable-process
check did not validate this user's Ghostty instance or whole-desktop layout.
Native CG evidence includes 74437, 74439 and 74441 at the same rectangle
(934, 38, 918, 1032). AX association was unresolved, and Space 1 was inactive;
these observations alone do not prove the identity or causality of every surface.
No further window mutations were made during this follow-up. Root cause and
exact transition remain unestablished. The operator's visible failure must not
be dismissed on the basis of passing counts or the mock test.
