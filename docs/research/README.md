# Research Index

Research files preserve measurements, external comparisons, and design input.
They are not current contracts: implementation behavior is defined by the active
docs and ADRs.

## Window Identity and Native Tabs

- [Native tabs as one layout window](native-tab-platform-observation-2026-09-11.md)
- [How other macOS window managers handle native tabs](other-macos-wms-native-tabs-2026-09-19.md)
- [Measured Space handover edge as an identity signal](space-handover-signal-2026-09-19.md)
- [Tab transparency design](tab-transparency-design-2026-09-19.md)
- [Anchor lineage and chrome identity](anchor-lineage-2026-09-19.md)
- [Window identity: number reuse, `windowNumber`, and `CFHash`](window-identity-2026-09-16.md)
- [Window identity in yabai, Rift, and PaperWM.spoon](window-identity-yabai-rift-paper-2026-09-18.md)

## Admission, Layout, and Control

- [Column Tabs runtime integration plan (then called Deck): tiling eligibility, floating, and command input](deck-runtime-integration-2026-10-25.md)
- [Window exclusion policy: DockDoor and AltTab](window-exclusion-policy.md)
- [Window tiling policy: yabai, AeroSpace, and Rift](window-tiling-policy.md)
- [TrellisWM comparison: standard windows, size constraints, and hidden degradation](trellis-wm-layout-and-visibility-2026-10-24.md)
- [TrellisWM eight-question evidence report](trelliswm-eight-questions-2026-10-24.md)
- [TrellisWM P0 size-semantics corrections](trelliswm-p0-corrections-2026-10-24.md)
- [Window admission rule synthesis](window-admission-rule-set-2026-09-18.md)
- [macOS window capability matrix](macos-window-capability-matrix.md)
- [macOS window control backends](macos-window-control-backends.md)
- [macOS window properties](macos-window-properties.md)
- [Floating window actions](FLOATING_WINDOW_ACTIONS_RESEARCH.md)
- [Focus acquisition and control](FOCUS_REFERENCE_RESEARCH.md)

## macOS Platform and Reliability

- [AX and CG call reliability](ax-reliability-2026-09-17.md)
- [Private APIs with SIP enabled](sip-on-private-api-2026-09-17.md)
- [Private `SLSOrderWindow` signature and measurements](sls-order-window-research.md)
- [Per-window `SLSOrderWindow` order-out prototype, 2026-10-26](order-out-probe-2026-10-26/README.md)
- [Native Spaces migration assessment](NATIVE_SPACES_MIGRATION_ASSESSMENT.md)
- [Private Spaces API projects](MACOS_PRIVATE_SPACES_API_PROJECTS.md)

## Bar and Input

- [Bar placement and interaction model](bar-placement-and-interaction-model-2026-10-10.md)
- [Bar click-to-focus latency](bar-click-focus-latency-2026-09-12.md)
- [Bar visibility in Mission Control: Transient vs Stationary](bar-transient-vs-stationary-2026-10-17.md)
- [Transient input jitter](transient-input-jitter-2026-10-17.md)

## Conventions

New time-bound research files use `topic-YYYY-MM-DD.md`. Older uppercase and
undated filenames are retained to avoid breaking historical links.
