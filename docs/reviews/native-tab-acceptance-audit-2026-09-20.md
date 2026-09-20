# Native-tab acceptance evidence audit

The historical acceptance report's pass is narrower than its original wording.
Replaying the Ghostty cycles/switch/multitab and Finder cycles/switch/rebuild
archives did not find column identity or sampled handover-frame drift. This
replay is not proof of whole-desktop transient correctness.

## Confirmed defects and corrections

- `observe.py` collected only the fixture PID's CG surfaces. Therefore the
  neighbour analyser could not observe another application's frame. Collection
  now covers the desktop, strips owner/title text, and explicitly records scope.
  Old captures are retained and the analyser returns `INCOMPLETE` (exit 2).
- The 120 ms sleep excluded collection time. Historical median intervals are
  typically 255–311 ms; input completed before subsequent sampling started.
  Corrected the report and driver comment; the designated tester is supplementing
  with sampling concurrent with input. Finite sampling still leaves gaps.
- 1104 archived samples included 101 synthetic fault-injection samples. The
  historical non-injected archive contains 1003 samples. Corrected the report.
- Native-frame comparisons truncated fractional coordinates and the neighbour
  filter excluded narrow windows. Comparisons now retain fractional coordinates
  and include all positive-size on-screen layer-zero windows.
- Analysers printed FAIL but returned success. Column and frame failures now
  produce exit 1, and all three scripts accept archived gzip inputs directly.
- Collection failures could become empty observations. Nonzero commands and
  invalid JSON now raise, instead of silently continuing with empty state.
  The documented exit-3/`status: partial` response remains usable and its issues
  are retained in each sample; partial native knowledge is not silently erased.

## Validation

- Replayed seven main operation archives: no column-identity failures and no
  frame changes at the observed handovers.
- Original fault-injection archive: 16 findings, exit 1; original Finder cycle
  archive: exit 0.
- Old Ghostty PID-only neighbour capture: explicitly incomplete, exit 2.
- Synthetic cross-application frame drift: exit 1; identical whole-desktop
  frames: exit 0.
- Live read-only CG probe: 353 surfaces across 62 PIDs, title text stripped.
- Failed command probe: `CalledProcessError`, not a successful observation.
- Python compilation and `git diff --check` pass.

Supplemental concurrent testing then exposed the Finder retirement-before-edge
defect. See [the reproduced failure and fix](native-tab-finder-retirement-fix-2026-09-20.md).
ADR 0013 remains the sole continuity rule.
