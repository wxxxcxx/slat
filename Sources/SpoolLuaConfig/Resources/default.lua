-- Spool configuration.
-- Every field is optional; anything you omit keeps the built-in default.

padding = { top = 12, bottom = 12, left = 12, right = 12 }
gap = 12
offscreenCorner = "bottomRight"
iconOnlyThreshold = { width = 200, height = 150 }
snapshotRefreshIntervalMs = 500
minContainerSize = { width = 80, height = 80 }
windowCornerRadius = 10
focusWrapping = "off"

-- Keybindings. Change the chords, or delete an entry to drop that binding.
-- Set keys = {} to have no global hotkeys at all.
keys = {
  { chord = "cmd+alt+r", action = "reconcile" },
  { chord = "cmd+alt+h", action = "focusLeft" },
  { chord = "cmd+alt+l", action = "focusRight" },
  { chord = "cmd+alt+k", action = "focusUp" },
  { chord = "cmd+alt+j", action = "focusDown" },
  { chord = "cmd+alt+p", action = "focusParent" },
  { chord = "cmd+alt+c", action = "focusChild" },
  { chord = "cmd+alt+t", action = "toggleTiling" },
  { chord = "cmd+alt+f", action = "focusFloating" },
  { chord = "cmd+alt+g", action = "focusTiling" },
  { chord = "cmd+alt+v", action = "toggleFloating" },
  { chord = "cmd+alt+q", action = "quit" },
}
