# Final integration screenshots — 2026-10-28

The original screenshot directory was about 64 MB, mostly full-screen
ScreenCaptureKit captures of roughly 3.4--3.5 MB each plus intermediate hover
scan frames. This archive keeps the window-sized crops needed to audit the
visual acceptance while avoiding a full copy of the desktop evidence.

## Archived crops

| File | Dimensions | Purpose |
| --- | ---: | --- |
| `D-tooltip-icons-crop.png` | 200×300 | Column Tabs tooltip/icon context |
| `D-tooltip-bar-crop.png` | 80×2082 | Bar overlap and tooltip-context crop |
| `E-before-bar-pill.png` | 1400×124 | Baseline Bar panel |
| `E-custom-bar-pill.png` | 1400×124 | Customized Bar panel |
| `E-bar-hover-center-crop.png` | 1800×186 | Centered hover/tooltip crop |
| `E-press-scale-0.5-held.png` | 504×62 | Held press-scale state |
| `E-tabs-bar-window.png` | 56×2082 | Tabs Bar window |
| `E-hover-window-icon.png` | 504×62 | Window-icon hover state |
| `E-typo-old-config-tooltip.png` | 440×140 | Old configuration still active after rejected reload |
| `E-main-bar-tooltip-sc.png` | 334×50 | Main Bar tooltip |
| `E-baseline-bar-hover-center.png` | 324×62 | Baseline hover comparison |

## Not archived

- The full-screen `D-tooltip-true-*.png` and `D-tooltip-false-*.png` captures are
  each roughly 3.5 MB. The corresponding presentation and window JSON files are
  archived, and the report retains the original full-screen filenames.
- `FINAL-desktop.png` is a 2.5 MB full-screen capture and is not required to
  audit the reported values; the final layout, presentation, and per-window JSON
  files are archived.
- The multi-megabyte `E-before-custom.png`, `E-custom-bar.png`,
  `E-bar-hover-center.png`, and `E-main-bar-revealed.png` full-screen originals
  are represented by the lightweight crops above. The `E-hover-scan/` working
  frames are omitted as redundant intermediate captures.
- No complete user configuration or baseline configuration file is archived
  because it may contain personal settings. The report records both SHA-256
  digests instead.

The archived images are byte-for-byte copies of the selected source crops; no
image was resized or re-rendered.
