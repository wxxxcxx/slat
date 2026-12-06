use super::super::{ConfigFormat, load_value, parse_source};
use spool_domain::LayoutConfig;

pub(super) fn toml(source: &str) -> String {
    source.replace('\'', "\"")
}

pub(super) fn parse(source: &str) -> Result<LayoutConfig, crate::ConfigError> {
    parse_source(source, "config.toml")
}

pub(super) fn slot(value: usize) -> std::num::NonZeroUsize {
    std::num::NonZeroUsize::new(value).unwrap()
}

pub(super) fn parse_value(source: &str, format: ConfigFormat, name: &str) -> String {
    load_value(source, format, name).unwrap().canonical_form()
}

pub(super) const PARITY_TOML: &str = r##"
schemaVersion = 1
spacePadding = { top = 4, bottom = 6, left = 8, right = 10 }
containerPadding = 12.5
loopHz = 30
floatingMoveStep = 13
offscreenCorner = "left"
snapshotRefreshIntervalMs = 250
minContainerSize = { width = 100, height = 120 }
windowCornerRadius = 8
focusWrapping = "workspace"
backdrop = { enabled = false, dragTarget = { background = "#11223344", border = "accent" } }
standinControls = { enabled = false, blur = true }
ratioPresets = [0.2, 0.3333333333333333, 0.5, 0.8]
ratioStep = 0.1
spaceSwitchAnimation = "stretch"
spaceStretchDurationMs = 120
keys = [
  { chord = "alt+r", action = "reconcile" },
  { chord = "alt+1", action = "switchSpace", index = 2 },
]
[windowRules]
enabled = false
adoptExisting = true

[[windowRules.rules]]
name = "finder-floats"
match = { appName = "Finder", titleRegex = " - Finder$" }
action = { floating = true }

[[windowRules.rules]]
match = { bundleId = "com.apple.systempreferences" }
action = { ignore = true }
"##;

pub(super) const PARITY_YAML: &str = r##"
schemaVersion: 1
spacePadding: { top: 4, bottom: 6, left: 8, right: 10 }
containerPadding: 12.5
loopHz: 30
floatingMoveStep: 13
offscreenCorner: left
snapshotRefreshIntervalMs: 250
minContainerSize: { width: 100, height: 120 }
windowCornerRadius: 8
focusWrapping: workspace
backdrop:
  enabled: false
  dragTarget: { background: "#11223344", border: accent }
standinControls: { enabled: false, blur: true }
ratioPresets: [0.2, 0.3333333333333333, 0.5, 0.8]
ratioStep: 0.1
spaceSwitchAnimation: stretch
spaceStretchDurationMs: 120
keys:
  - { chord: alt+r, action: reconcile }
  - { chord: alt+1, action: switchSpace, index: 2 }
windowRules:
  enabled: false
  adoptExisting: true
  rules:
    - name: finder-floats
      match: { appName: Finder, titleRegex: " - Finder$" }
      action: { floating: true }
    - match: { bundleId: com.apple.systempreferences }
      action: { ignore: true }
"##;
