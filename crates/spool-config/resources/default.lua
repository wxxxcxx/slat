-- Spool configuration.
-- Every field is optional; anything you omit keeps the built-in default.

padding = { top = 12, bottom = 12, left = 12, right = 12 }
gap = 12
loopHz = 60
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

  -- Swap the focused window with the nearest window in that direction.
  -- Use action = "swap" only when you intentionally want whole container subtrees.
  { chord = "alt+shift+h", action = "swapWindow", direction = "left" },
  { chord = "alt+shift+l", action = "swapWindow", direction = "right" },
  { chord = "alt+shift+k", action = "swapWindow", direction = "up" },
  { chord = "alt+shift+j", action = "swapWindow", direction = "down" },

  -- Switch the Focus Display between ordinary desktop Spaces.
  { chord = "alt+cmd+left", action = "switchSpace", direction = "prev" },
  { chord = "alt+cmd+right", action = "switchSpace", direction = "next" },

  -- Move the focused container to another Space without following it.
  { chord = "alt+cmd+shift+left", action = "moveContainerToSpace", direction = "prev" },
  { chord = "alt+cmd+shift+right", action = "moveContainerToSpace", direction = "next" },

  -- Move keyboard focus between displays.
  { chord = "ctrl+alt+h", action = "focusDisplay", direction = "left" },
  { chord = "ctrl+alt+l", action = "focusDisplay", direction = "right" },
  { chord = "ctrl+alt+k", action = "focusDisplay", direction = "up" },
  { chord = "ctrl+alt+j", action = "focusDisplay", direction = "down" },

  -- Move the focused container to another display without following it.
  { chord = "ctrl+alt+shift+h", action = "moveContainerToDisplay", direction = "left" },
  { chord = "ctrl+alt+shift+l", action = "moveContainerToDisplay", direction = "right" },
  { chord = "ctrl+alt+shift+k", action = "moveContainerToDisplay", direction = "up" },
  { chord = "ctrl+alt+shift+j", action = "moveContainerToDisplay", direction = "down" },
}
