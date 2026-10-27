-- Spool configuration. Changes are hot-reloaded on save.
spool.setup {
  options = {
    -- Full inventory sweeps on each heartbeat and mouse-up. Set false to
    -- skip those sweeps; frame/focus heartbeats, structural changes (Space,
    -- display, wake), scoped notifications and explicit reconcile still run.
    -- automatic_reconcile = true,
    -- New stacks start balanced. A manual height edit switches that column to
    -- custom; Space Layout Equalize returns it to balanced.
    -- stack_balance_on_enter = true,
    -- The mode a column starts in: "auto" derives it from the column's content
    -- (Stack while it fits the viewport, Tabs once it overflows), "stack" pins
    -- every new column to Stack, and "tabs" pins every new column to Tabs.
    -- `spool space layout column-mode` pins one column instead.
    -- column_default_mode = "auto",
    -- Raw scroll delta that advances one Column Tabs item. Default: 1.0.
    -- tabs_scroll_threshold = 1.0,
    -- Width ratios used by `window width cycle`. The first is also the floor for
    -- non-cycling `window width shrink` on tiled columns; floating resize uses
    -- native limits and a 100 px policy floor instead.
    -- They are percentages of the usable viewport; no side chrome changes them.
    -- window_width_presets = { 0.25, 0.33333, 0.5, 0.66667, 0.75, 1.0, 1.5, 2.0 },
    -- One viewport-ratio step for width or height grow/shrink. Default: 0.10.
    -- window_resize_step = 0.10,
  },
  -- Column Tabs: a column whose content overflows shows one stack item at a
  -- time, with a clickable floating bar of application icons. The bar takes no
  -- width and no height from any column: it is drawn outside the column's
  -- layout, so it can cover another window, a padding band, a gap, or a screen
  -- edge. Reserve your own gap or padding if you want the bar to have room.
  column_tabs = {
    bar_position = "left", -- "left", "right", "top", or "bottom"
    bar_thickness = 28, -- points; 16-72. The bar's thickness, not column width.
    bar_length_ratio = 1.0, -- 0.1-1.0 of the column edge the bar follows.
    bar_alignment = "center", -- "start", "center", or "end" along that edge.
    bar_offset = 0, -- points outward; negative overlaps the content on purpose.
    icon_size = 16, -- points; 6-48, and it must fit inside bar_thickness.
    icon_padding = 2, -- points kept on each side of an icon; icon + 2*padding <= bar_thickness.
    icon_spacing = 0, -- points between two icon cells.
    corner_radius = 6, -- points.
    background_color = "#0F0F0F8C", -- plate fill; #RRGGBB or #RRGGBBAA.
    active_color = "#FFFFFF38", -- fill behind the active item's icon.
    hover_color = "#FFFFFF24", -- fill behind the icon under the pointer.
    pressed_color = "#FFFFFF40", -- fill behind the icon being pressed.
    tooltip = true, -- show the window title on hover; false registers no tooltip.
  },
  -- Editable preferences, not built-in window classification. Higher priority
  -- wins per field; equal priorities use rule-name order. Omit a matcher to
  -- match every value. Existing init.lua files are never rewritten on upgrade.
  windows = {
    default_dialog = { subrole = "AXDialog", floating = true, priority = -100 },
    default_system_dialog = { subrole = "AXSystemDialog", floating = true, priority = -100 },
    default_floating = { subrole = "AXFloatingWindow", floating = true, priority = -100 },
    default_system_settings = { bundle_id = "com.apple.systempreferences", floating = true, priority = -100 },
    default_keeping_you_awake = { bundle_id = "info.marcel-dierkes.KeepingYouAwake", floating = true, priority = -100 },
  },
  bar = {
    notch_side = "balanced", -- "balanced", "left", or "right" on notched screens.
    icon_size = 0, -- 0 fits the available height, up to 20pt.
    vertical_padding = 3,
    horizontal_padding = 6,
    workspace_spacing = 5,
    window_spacing = 3,
    background_color = "#00000000",
    border_color = "#FFFFFF29",
    border_width = 0,
    corner_radius = 9, -- the pill's bottom corners (its top edge is glued to
                       -- the screen top and never rounds).
    show_shadow = false,
    selection_color = "#0A84FFFF",
    active_workspace_color = "#0A84FF33",
    inactive_workspace_color = "#80808026",
    workspace_corner_radius = 4,
    show_focus_ring = true,
    focus_ring_width = 2,
    show_workspace_labels = true,
    label_font_size = 11,
    foreground_color = "auto", -- System label color, or an RGB/RGBA hex color.
    show_mission_control = true,
    show_desktop = true,
    auto_hide = true, -- slide the pill up out of the screen when the pointer
                      -- leaves it, leaving only the 2pt sliver; false keeps
                      -- the pill up until the toggle puts it away.
    reveal_on_focus_change = true, -- bring the pill back on every Space
                      -- switch and window-focus change, and put it away
                      -- again after a few idle seconds. Needs auto_hide.
    collapse_inactive_spaces = false, -- false keeps Spaces you are not on at the
                                      -- width their columns need (one icon per
                                      -- window); true shrinks them into a compact
                                      -- deck of up to four icons.
    -- Appearance tuning. Every default below is the value the Bar drew with
    -- before these keys existed, so leaving them alone changes nothing.
    collapsed_icon_step = 5, -- points between two deck layers; 1-24.
    toolbar_icon_scale = 0.62, -- toolbar symbol size / button width; 0.3-1.0.
                              -- Never drawn below 11pt or above the button.
    hover_color = "#FFFFFF24", -- wash behind the icon under the pointer.
    hover_corner_radius = 6, -- points; 0-20.
    press_scale = 0.86, -- a held press shrinks the icon to this scale; 0.5-1.0.
    selection_fill_opacity = 0.35, -- focus fill keeps this much of
                                   -- selection_color's alpha; 0-1. The outline
                                   -- and the indicator keep all of it.
    tooltip_delay_ms = 300, -- hover hold before the title tooltip; 0-5000.
                            -- 0 shows it on the first frame.
    tooltip_background_color = "#000000C7",
    tooltip_foreground_color = "#FFFFFF",
    tooltip_corner_radius = 6, -- points; 0-20.
    workspace_label_min_width = 24, -- points a label reserves and never goes
                                    -- below; 0-200.
    workspace_label_max_width = 120, -- points a label never exceeds; 0-400, and
                                     -- never below workspace_label_min_width.
  },
}

-- spool.bind("alt+b", spool.action.window.balance)
-- spool.bind("alt+equal", spool.action.window.grow_width)
-- spool.bind("alt+minus", spool.action.window.shrink_width)
-- spool.bind("alt+0", spool.action.window.cycle_width)
-- spool.bind("alt+m", spool.action.mission_control)
-- spool.bind("alt+d", spool.action.show_desktop)
-- spool.on("window_focused", function(e) spool.log("focused " .. e.window_id) end)
