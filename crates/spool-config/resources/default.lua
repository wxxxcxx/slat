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
  { chord = "alt+r", action = "reconcile" },
  { chord = "alt+h", action = "focusLeft" },
  { chord = "alt+l", action = "focusRight" },
  { chord = "alt+k", action = "focusUp" },
  { chord = "alt+j", action = "focusDown" },
  { chord = "alt+p", action = "focusParent" },
  { chord = "alt+c", action = "focusChild" },
  { chord = "alt+t", action = "toggleTiling" },
  { chord = "alt+f", action = "focusFloating" },
  { chord = "alt+g", action = "focusTiling" },
  { chord = "alt+v", action = "toggleFloating" },
  { chord = "alt+q", action = "quit" },
}
