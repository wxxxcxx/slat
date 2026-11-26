-- Spool configuration.
-- This file is optional: when it is missing Spool runs on the built-in
-- defaults and never creates it automatically.
-- Every field is optional; anything you omit keeps the built-in default.

-- Inset from the display's visible frame to the Space's inner area.
spacePadding = { top = 6, bottom = 6, left = 6, right = 6 }

-- Uniform inset from each container rect to its usable (window) rect.
-- Adjacent windows are 2 * containerPadding apart.
containerPadding = 6
loopHz = 60
floatingMoveStep = 24
offscreenCorner = "bottomRight"
snapshotRefreshIntervalMs = 500
minContainerSize = { width = 80, height = 80 }
windowCornerRadius = 10

-- Status backdrop: appears only for focus, dragging, split resizing and
-- maximize; it is not a permanent border around every window. Each colour is
-- "none", "white", "label", "accent", "#RRGGBB" or "#RRGGBBAA".
-- A semantic background colour is drawn at 12% alpha; hex keeps its own alpha.
-- The drag states only use `background` here: their `border` entries are
-- reserved for the later Floating overlay stage that draws the drag outlines.
backdrop = {
  enabled = true,
  focus = { background = "none", border = "white" },
  dragSource = { background = "none", border = "white" },
  dragTarget = { background = "none", border = "accent" },
  dragTargetActive = { background = "none", border = "white" },
  splitResize = { background = "accent", border = "accent" },
  maximized = { background = "none", border = "accent" },
}

-- Snapshot Proxy traffic lights and the blur band that covers the lights
-- baked into the snapshot. `enabled = false` restores the plain stand-in;
-- `blur = false` keeps the buttons but leaves the snapshot's lights visible.
standinControls = { enabled = true, blur = true }

focusWrapping = "off"

-- Preset focused-window shares visited by the ratio cycle shortcut. Values must
-- be strictly ascending and stay within 0.1 through 0.9.
ratioPresets = { 0.2, 1/3, 0.382, 0.5, 0.618, 2/3, 0.8 }

-- Focused-share delta applied by the ratio grow/shrink shortcuts.
ratioStep = 0.05

-- On-screen real→real window moves/resizes may use the application's own
-- frame animation. Park, restore and proxy reveal always stay instant.
windowFrameAnimation = true

-- Space Switch transition. `system` plays macOS's own transition; `stretch`
-- plays a controllable swipe of spaceStretchDurationMs milliseconds (0..1000);
-- `instant` uses the original single-step swipe. Misspelled top-level keys are
-- ignored, so check `spool config effective` after editing these names.
spaceSwitchAnimation = "system"
spaceStretchDurationMs = 250

-- Keybindings. Change the chords, or delete an entry to drop that binding.
-- Set keys = {} to have no global hotkeys at all.
keys = {
  { chord = "alt+r", action = "reconcile" },

  -- Focus within the current Window Chain.
  { chord = "alt+h", action = "focusLeft" },
  { chord = "alt+l", action = "focusRight" },
  { chord = "alt+k", action = "focusUp" },
  { chord = "alt+j", action = "focusDown" },
  { chord = "alt+home", action = "focusFirst" },
  { chord = "alt+end", action = "focusLast" },

  -- Toggle the focused window between layers and move focus between layers.
  { chord = "alt+f", action = "toggleWindowLayer" },
  { chord = "alt+g", action = "focusOtherLayer" },
  { chord = "alt+enter", action = "maximize" },

  -- Adjust the focused window's share of its innermost split boundary.
  { chord = "alt+0", action = "layoutRatioCycle" },
  { chord = "alt+equal", action = "layoutRatioGrow" },
  { chord = "alt+minus", action = "layoutRatioShrink" },

  -- Move a focused floating window one step, or swap its tiling neighbour.
  { chord = "alt+shift+h", action = "swap", direction = "left" },
  { chord = "alt+shift+l", action = "swap", direction = "right" },
  { chord = "alt+shift+k", action = "swap", direction = "up" },
  { chord = "alt+shift+j", action = "swap", direction = "down" },
  { chord = "alt+shift+home", action = "insertFirst" },
  { chord = "alt+shift+end", action = "insertLast" },

  -- Switch and move between ordinary desktop Spaces.
  { chord = "alt+[", action = "switchSpace", direction = "prev" },
  { chord = "alt+]", action = "switchSpace", direction = "next" },
  { chord = "alt+shift+[", action = "moveContainerToSpace", direction = "prev" },
  { chord = "alt+shift+]", action = "moveContainerToSpace", direction = "next" },

  -- alt+1..9 switch to the display's 1st..9th Space in its own Space order.
  { chord = "alt+1", action = "switchSpace", index = 1 },
  { chord = "alt+2", action = "switchSpace", index = 2 },
  { chord = "alt+3", action = "switchSpace", index = 3 },
  { chord = "alt+4", action = "switchSpace", index = 4 },
  { chord = "alt+5", action = "switchSpace", index = 5 },
  { chord = "alt+6", action = "switchSpace", index = 6 },
  { chord = "alt+7", action = "switchSpace", index = 7 },
  { chord = "alt+8", action = "switchSpace", index = 8 },
  { chord = "alt+9", action = "switchSpace", index = 9 },
  { chord = "alt+shift+1", action = "moveContainerToSpace", index = 1 },
  { chord = "alt+shift+2", action = "moveContainerToSpace", index = 2 },
  { chord = "alt+shift+3", action = "moveContainerToSpace", index = 3 },
  { chord = "alt+shift+4", action = "moveContainerToSpace", index = 4 },
  { chord = "alt+shift+5", action = "moveContainerToSpace", index = 5 },
  { chord = "alt+shift+6", action = "moveContainerToSpace", index = 6 },
  { chord = "alt+shift+7", action = "moveContainerToSpace", index = 7 },
  { chord = "alt+shift+8", action = "moveContainerToSpace", index = 8 },
  { chord = "alt+shift+9", action = "moveContainerToSpace", index = 9 },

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

  { chord = "ctrl+alt+shift+cmd+q", action = "quit" },
}
