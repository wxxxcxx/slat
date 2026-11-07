# Configuration Guide

Spool uses one Lua configuration for the window manager and built-in Bar.
Configuration discovery checks these locations in order:

1. `$SPOOL_LUA` (an existing file)
2. `$HOME/.spool.lua`
3. `$XDG_CONFIG_HOME/spool/init.lua` (normally `~/.config/spool/init.lua`)

If none exists, Spool creates the [default init.lua](../config/default.lua) in the
XDG config directory without overwriting an existing script. TOML configuration
(`spool.toml`, `bar.toml`, `~/.spool`, and `SPOOL_CONFIG`) is no longer supported.
Existing TOML files are left untouched but are not read, created, or watched.

Save the active script to reload settings, Bar appearance, and keybindings.
A failed reload keeps the last working configuration. Omitted settings use
built-in defaults; removing `bar` or `spool.setup` also restores their defaults.
Builds without the `lua` feature use built-in defaults only.

Numeric settings must be finite. NaN and positive or negative infinity fail
`spool.setup` before the candidate configuration is published; a failed reload
keeps the working configuration. Finite values retain the documented ranges
and existing clamping behavior.

All sections below belong inside one `spool.setup { ... }` call.
Examples show standalone calls; merge their sections when combining them.

---

## 1. Global Options (`options`)

General behavior settings for the window manager.

| Option | Type | Default | Description |
| :--- | :--- | :--- | :--- |
| `focus_follows_mouse` | Boolean | `true` | If enabled, the window under the mouse cursor will automatically gain focus. |
| `mouse_follows_focus` | Boolean | `true` | If enabled, the mouse cursor will warp to the center of the focused window when focus changes via keyboard, and to the center of the display's usable area when `window center` is invoked. |
| `horizontal_mouse_warp` | Integer ``(-1, 1)`` | Off | If enabled, the mouse will warp to another screen above or below, when touching the left or right edge. The direction depends on the direction - a negative value will cause the left edge to warp to a screen above and the right edge to a screen below. This allows having horizontal positioning of displays while having them aligned in a virtual layout in macOS settings. The cursor lands at the *opposite* edge of the target display (preserving cursor flow), with the source's relative Y position. Carries pre-warp horizontal velocity to avoid a "standing start", and skips the warp when the equivalent Y has no position on the target — matching macOS's native side-by-side behavior for displays of unequal height. (inspired by https://github.com/mogenson/WarpMouse.spoon) |
| `horizontal_mouse_warp_offset` | Integer (px) | `0` | Vertical pixel offset applied to the `horizontal_mouse_warp` landing position, signed by warp direction. Positive values shift the cursor lower when warping to a display *below* (in macOS arrangement) and higher when warping to one *above*. Use to compensate for physical desk arrangement differing from the macOS arrangement (e.g. portrait monitor sitting physically higher or lower than the laptop). |
| `window_width_presets` | Array (Float) | `[0.25, 0.33333, 0.5, 0.66667, 0.75, 1.0, 1.5, 2.0]` | Ordered, non-empty, finite, positive, strictly increasing viewport-ratio presets used by `window width cycle`. The first preset is also the lower bound for non-cycling `window width shrink` on a tiled column; a floating window instead stops at the larger of 100 px and its native minimum width. Values above `1.0` create a horizontally scrollable oversized window. A column's width is its window content area, excluding the Column Tabs bar; 100% is the usable display viewport. |
| `window_resize_step` | Float | `0.10` | One width or height grow/shrink step as a viewport ratio. Width uses viewport width and height uses viewport height for tiled and floating windows; width steps do not cycle. Must be finite and positive. |
| `animation_speed` | Float | *None* | Speed of window animations. Comfortable range is from 8 to 20. Unset or set to a very high value to effectively disable animations. |
| `position_mode` | String | `"visible"` | Where the focused window sits on its display, applied on any observed focus change, and the source of the strip's scroll range. One of `"center"`, `"left"`, `"right"`, `"visible"`, `"packed"`. `center`, `left` and `right` are **Fixed**: the focused window is placed at that screen side even when it is already visible. `visible` moves the strip only when the focused window is not fully on screen. `packed` is the strictest: it uses the core scroll range and nothing more, so the content always covers the viewport and at least one window stays on screen, with no scroll allowance. The other modes add a scroll allowance that lets one window sit flush against a display edge (`center` adds half of it). |
| `sliver_height` | Float (0.1–1.0) | `1.0` | Vertical ratio of off-screen windows kept visible to prevent macOS from relocating them. |
| `sliver_width` | Integer (px) | `5` | Horizontal width of off-screen windows kept visible. |
| `menubar_height` | Integer (points) | *Auto* | Manually override the detected macOS menubar height. The override joins the display's one authoritative menu-bar band, so it also moves the Bar panel, not just the layout. |
| `stack_balance_on_enter` | Boolean | `true` | New stack columns start in balanced mode and try to give every item the same height within native minimum/maximum constraints. A manual height edit switches that column to custom shares; `space layout equalize` returns it to balanced. Disable to start new columns with custom shares. |
| `floating_window_move_step` | Integer (px) | `20` | Distance a floating window moves for each directional `window move` action. |
| `mouse_resize_modifier` | String | *None* | If enabled allows window resizing using mouse movement. For example `cmd + shift` will allow resizing of the window when holding those keys. Proximity of the pointer to left or right window edge determines which side will be adjusted. |
| `experimental_space_control` | Boolean | `false` | Enables capability-probed private Space control. The current backend may focus a Space on the active display or move windows to a user Space; create/delete remain unavailable. This never injects into Dock and does not require disabling SIP. |
| `automatic_reconcile` | Boolean | `true` | Enables full application inventory sweeps on the one-second heartbeat and mouse-up. Disabling skips only these sweeps: frame/focus heartbeats, Space/display changes, wake, Mission Control exit, scoped notifications and explicit `reconcile-windows` requests still reconcile. |
| `space_switch_animation` | Boolean | `true` | Uses the native Mission Control animation when focusing a Space. Requires macOS's “Move left/right a space” shortcuts to be enabled. When disabled, Spool uses the instant high-velocity gesture path. |
| `column_default_mode` | String | `"auto"` | The mode a column starts in: `"auto"` derives it from the column's content (Stack while the content fits the viewport, Tabs once it overflows), `"stack"` pins every new column to Stack, and `"tabs"` pins every new column to Tabs. A column pinned with `spool space layout column-mode` keeps its own mode and ignores this default. |

### Column mode and the column default

A column presents in exactly one of two real modes:

- **Stack** lays the column's items out one below the other at their authored
  heights, and scrolls the column when the content is taller than the viewport.
- **Tabs** gives every item the visible viewport and remembers which one is in
  front.

`column_default_mode` decides which mode a column starts in. It has three values
and is strict like every other option: an unknown value rejects the whole
configuration, and the last working configuration stays active after a failed
reload.

```lua
spool.setup {
    options = {
        column_default_mode = "auto",
    },
}
```

- `"auto"` (the default) follows the content. A column whose content height is at
  most the viewport height stays Stack; only strict overflow selects Tabs.
- `"stack"` starts every column in Stack, even when its content overflows. The
  column then scrolls vertically instead of becoming a Tabs column.
- `"tabs"` starts every column in Tabs, even when its content would fit as Stack.

`auto` is not a stored mode: it is the instruction to derive one. A column that
was pinned with `spool space layout column-mode stack|tabs` states its own mode,
and that pin wins over the configured default and over the content. The pin
travels with its column through a reorder, a move, and a Space handover; a column
that is merged into another keeps the receiving column's pin, and a column that
is split off starts again at the default. `spool space layout column-mode clear`
removes the pin, after which the column follows the configured default again.

The removed `tabs_runtime` and `deck_runtime` options are rejected by name at
load time, with an error that names `column_default_mode`. They are not aliases:
Column Tabs is the product path and has no off or diagnostic spelling.

Turning off `experimental_space_control` cancels pending follow-up Space/window
focus, including follows waiting for membership confirmation. It does not undo
native movement already submitted; Spool still observes and reconciles the
result. Reenabling control does not resume canceled follows. Platform focus
events that were already issued cannot be recalled.

Hiding or minimizing a moved window also cancels its pending follow-up focus;
showing it later does not resume that follow. Moving an already hidden or
minimized window retains that state and updates its remembered tiled destination.

An accepted explicit window selection, successful Space selection, or newer
follow supersedes older pending follows. Automatic focus restoration does not.
Canceling a follow never rolls back a native movement already submitted.

Direct window-by-ID focus, including Bar window clicks, requires a currently
observed visible owning Space. Floating or hidden windows do not bypass that
check, and enabling Space control does not change it. Bound script `focus`
retains its explicit native-activation request behavior.

---

Numeric shortcuts include both user and fullscreen Spaces in the order returned
by `spool.query_spaces()`. The same order drives bounded adjacent-Space bindings such as
`Option+[` / `Option+]` or `Ctrl+Option+Left/Right`; reaching the first or last
numbered Space is a no-op.

The example Lua configuration binds `Shift+Option+1...7` to move the focused
window, switch to the destination Space, and focus it after macOS confirms the
move. `Shift+Control+Option+1...7` keeps the original move-without-following
behavior.

---

## 2. Padding (`padding`)

Sets the margins at the edges of the screen.

| Option | Type | Default | Description |
| :--- | :--- | :--- | :--- |
| `top` | Integer (px) | `0` | Padding at the top of the screen. |
| `bottom` | Integer (px) | `0` | Padding at the bottom of the screen. |
| `left` | Integer (px) | `0` | Padding at the left edge. |
| `right` | Integer (px) | `0` | Padding at the right edge. |

---

## 3. Swipe & Gestures (`swipe`)

Configure trackpad gestures and scroll-wheel window sliding.

| Option | Type | Default | Description |
| :--- | :--- | :--- | :--- |
| `sensitivity` | Float (0.1–2.0) | `0.35` | Multiplier for swipe distance. |
| `deceleration` | Float (1.0–10.0) | `4.0` | Rate at which inertia slows down after a swipe. |
| `step` | Float | `1.0` | How much accumulated scroll or swipe distance fires one discrete binding. Lower is more sensitive. Route bindings ignore it. |

### `swipe.gesture`
| Option | Type | Default | Description |
| :--- | :--- | :--- | :--- |
| `fingers_count` | Integer | *None* | Finger count for the *unbound* swipe gesture. Set to 3 or more to enable it. A finger count named by a `swipe` binding is intercepted regardless. |
| `direction` | String | `"Natural"` | Direction of movement: `"Natural"` or `"Reversed"`. |
| `vertical` | Boolean | `true` | Let vertical gestures scroll the current Space's horizontal layout strip. Disable it to leave vertical gestures to macOS. |

When `fingers_count` is omitted or set below 3, Spool leaves native macOS gestures alone unless a `swipe` binding names that finger count. If macOS uses three-finger horizontal swipes for Spaces, bind the gestures you want instead, or configure a different finger count.

---

## 4. Keybindings (`spool.bind`)

Use `spool.bind(chord, spool.action.window.focus_west)` to map a chord to an action. The first argument can also be an array of chord strings.

Format: `"modifier+modifier+key"`. For example `alt+shift+j` and `cmd+j`. A
scroll direction can stand where the key stands, which is [Scroll
chords](#scroll-chords).

Available modifiers are:
- `alt`, `lalt`, `ralt`
- `ctrl`, `lctrl`, `rctrl`
- `cmd`, `lcmd`, `rcmd`
- `shift`, `lshift`, `rshift`
- `fn`

For key names, action functions, and callback examples, see the
[Lua Scripting Guide](SCRIPTING.md#keybindings).

```lua
spool.bind("cmd+h", spool.action.window.focus_west)
spool.bind("alt+n", spool.action.window.focus_next)
spool.bind("alt+p", spool.action.window.focus_previous)
spool.bind("alt+shift+h", spool.action.window.move_west)
spool.bind("alt+minus", spool.action.window.shrink_width)
spool.bind("alt+equal", spool.action.window.grow_width)
spool.bind("alt+0", spool.action.window.cycle_width)
spool.bind("alt+s", spool.action.window.toggle_stack)
spool.bind("alt+r", spool.action.window.reveal)
```

`reveal` scrolls both the strip and the focused window's column so that window is
visible: the way back after you have scrolled it out of view by hand. It takes an
optional position mode, and without one it uses the configured `position_mode`.
`center` centers on both axes; the other modes perform the smallest vertical move
needed to expose the window. An explicit mode needs a handler, because the bare name
is the function itself and would be called at binding time:

```lua
spool.bind("alt+shift+r", function() spool.action.window.reveal("center") end)
spool.bind("alt+v", spool.action.window.toggle_tiled_visibility)
```

`focus_next` and `focus_previous` walk one cycle that spans both layers of the
current Space: the tiled windows in strip order first, then the visible floating
windows in stable window-ID order, wrapping from the last floating window back to
the first tiled one. A floating window is therefore reachable with one press from
a tiled focus, and the reverse. `focus_other_layer` switches layer explicitly; it
is not needed for the cycle.

### Scroll and swipe chords

An input event that is not a key can stand where the key stands, so one
`spool.bind` surface carries keys, scrolls and swipes.

| Event | Means |
| --- | --- |
| `scrollup`, `scrolldown`, `scrollleft`, `scrollright` | A wheel detent, or a trackpad scroll, in that direction |
| `swipe3up`, `swipe3left`, `swipe4down`, … | A trackpad swipe with that many fingers (2–5) in that direction |

The direction names where the view moves, and it means the same thing for a wheel
and a trackpad.

The handler decides what happens:

```lua
-- A route: the continuous displacement belongs to that surface. Smooth
-- scrolling, inertia, sensitivity and deceleration still apply.
spool.bind("alt+scrollleft",  spool.action.strip.scroll)
spool.bind("alt+scrollright", spool.action.strip.scroll)
spool.bind("alt+scrollup",    spool.action.column.scroll)
spool.bind("alt+scrolldown",  spool.action.column.scroll)

-- An action: the movement accumulates and the action fires once per
-- `swipe.step` of distance.
spool.bind("ctrl+scrollup",   spool.action.window.focus_north)
spool.bind("ctrl+scrolldown", spool.action.window.focus_south)

-- Different finger counts, different purposes.
spool.bind("alt+swipe3up",    spool.action.window.reveal)
spool.bind("alt+swipe4left",  spool.action.space.focus_previous)
```

`spool.action.strip.scroll` sends the movement to the horizontal strip; vertical
input bound to it moves the strip instead of scrolling a column.
`spool.action.column.scroll` sends it to the column only, so it never falls
through to the strip.

Movement no binding claims belongs to the application, exactly like an unbound
key.

`toggle_tiled_visibility` parks the current Space's tiled windows at the screen
edge using a visible native sliver. It does not minimize, hide, or order out a
window. Columns to the left/right of the focused tile park on the corresponding
edge. The focused column (including its stacks and tabs) parks at the nearer
edge, choosing left on a tie. With floating focus, the most recently focused
eligible tile in this Space is the reference; with no tiled focus history, each
window uses its nearer edge. Directions are captured when hiding and do not
change with subsequent focus changes. A click on a visible sliver goes directly
to that native window; ordinary focus/reveal then scrolls it back into view.
There is no screen-edge input capture layered over the window.
A second invocation restores the windows
parked by this action; columns, stacks and tab order remain in the layout.
Floating windows, other Spaces, and windows already hidden or minimized are
excluded. Windows opened afterward remain visible. Parked tiles are excluded
from navigation and focus presentation. Closing or changing a parked window's
layout ownership releases its parking state.

The equivalent CLI action is `spool space layout toggle tiled-visibility`.

### Spaces

Spool owns one `LayoutStrip` per macOS Space. macOS remains the source
of truth for Space lifecycle, order, visibility, and fullscreen Spaces. Use
Mission Control or system gestures to navigate by default. Experimental
commands are documented in
[QUERY_AND_SUBSCRIBE_FORMAT.md](QUERY_AND_SUBSCRIBE_FORMAT.md).

See [QUERY_AND_SUBSCRIBE_FORMAT.md](QUERY_AND_SUBSCRIBE_FORMAT.md) for the
resource `list`/`inspect` responses and `spool session watch` event stream.

### Column width intent

Column ordinals start at 1. Width edits on a retained background Space are accepted
without focusing a window or switching Spaces:

```sh
spool space layout width 800 --space 77 --column 1
spool space layout width 75% --space 77 --column 1
spool space layout width inherit --space 77 --column 1
```

A number is a logical column-slot width in points; a percentage uses that Space's
usable viewport. `inherit` follows the applicable width rule or the first configured
width preset. An unknown viewport delays projection, while keeping the accepted
intent. Native eligibility is checked separately; becoming visible applies the latest
accepted width. A successful command acknowledges the state edit, not native completion.

### Displays

`window move-to-display next --follow`, `window move-to-display next --stay` and `mouse next-display` cycle
through display positions ordered by X, then Y, with display ID breaking ties.
Window commands start from the focused display; mouse commands start from the
screen containing the cursor. Up/down focus and tiled movement first use the
local layout, then select a screen in that direction, preferring horizontal
overlap and the nearest edge. Directional navigation does not wrap at the end.

An unknown/reconfiguring destination or ambiguous cursor ownership defers the
command. Mouse navigation selects a visible window on the destination when
possible; otherwise it lands at the center of that display's usable area.
These commands do not require experimental native Space control.

---

## 5. Window Rules (`windows`)

Define initial window behavior using optional AND-combined matchers. Rules sort
by descending `priority`, then ascending name. Each field uses the first explicit
value, including `false`; passthrough keys accumulate. See [Window policy](WINDOW_POLICY.md)
for admission, retries, editable defaults, and migration limits.

| Option | Type | Description |
| :--- | :--- | :--- |
| `title` | Regex | Optional window-title pattern. Omission imposes no title requirement. |
| `bundle_id` | String | Optional Bundle ID to match (e.g., `com.apple.Terminal`). |
| `role` | String | Optional exact AX role, e.g. `AXWindow`. |
| `subrole` | String | Optional exact AX subrole, e.g. `AXDialog`. |
| `priority` | Integer | Higher wins; default `0`. Shipped preferences use `-100`. |
| `floating` | Boolean | Start the tracked window outside the tiling layout. Unset, a window with no system chrome floats and everything else is decided by capability; `false` is an explicit request to tile. |
| `track` | Boolean | `false` excludes new candidates; `true` permits nonstandard independent subroles and elements whose role does not say `AXWindow`, and forces the process to be observed even when macOS reports it as unobservable. Cannot force menus, sheets, drawers, controls or attached windows into independent tracking. |
| `dont_focus` | Boolean | Prevent the window from taking focus when spawned. |
| `width` | Positive Float | Initial width ratio for the window. Values above `1.0` create an oversized, horizontally scrollable window. |
| `grid` | String | placement for floating windows: `"cols:rows:x:y:w:h"`. Requires exactly six finite numbers, positive column/row counts, and finite resulting ratios. Malformed strings are ignored, never partially parsed. |
| `horizontal_padding` | Integer | Gaps to the left/right of this window. |
| `vertical_padding` | Integer | Gaps to the top/bottom of this window. |
| `bindings_passthrough`| Array (String)| Keys that should bypass Spool and go directly to the app. |

**Example:**
```lua
spool.setup { windows = {
  terminal = {
    title = ".*",
    bundle_id = "com.apple.Terminal",
    horizontal_padding = 5,
    bindings_passthrough = { "ctrl+h", "ctrl+l" },
  },
} }
```

### Tracking LSUIElement or non-standard windows

Regular and Accessory applications, including menu-bar utilities commonly using
`LSUIElement`, are observed by default. Independent standard, floating, dialog,
and system-dialog windows do not need `track=true`. Purpose does not inherently
force float: the editable template supplies low-priority preferences, and existing
scripts are not rewritten or auto-merged.

Use `track=true` for verified independent windows with nonstandard subroles or a
misreported role (see [§准入契约 6](WINDOW_POLICY.md)); it still cannot promote a
role the policy reserves for chrome, such as `AXMenu`, `AXSheet` or `AXButton`.
Admission applies to new candidates: reloading `track=false` does not revoke
already tracked identities. Initial layout
rules do not reclassify every existing window on reload; pending defaults use new
rules, and dynamic settings keep their existing update behavior.

```lua
spool.setup { windows = {
  btt_main = {
    bundle_id = "com.hegenberg.BetterTouchTool",
    title = "BetterTouchTool",
    track = true,
  },
  btt_screenshot = {
    bundle_id = "com.hegenberg.BetterTouchTool",
    title = "Screenshot.*",
    floating = true,
  },
} }
```

### Layout Intent and Restarts

Retained layout intent exists only while Spool runs. A restart rebuilds it from
three sources, in order:

| Rebuilt | Configured rule | Native observation | Default |
| --- | --- | --- | --- |
| Floating or tiled | `floating` | - | admission default |
| Column width | `width` (a ratio) | the admitted window's width, adopted once | config default ratio |
| Stack height shares | - | observed heights | equal |
| Stack height policy | `stack_balance_on_enter` | - | balanced for a new column |
| Floating position | `grid` | the window's own position at launch | placed in the viewport |
| Which Space a window is in | - | native membership | the visible Space |
| Which window a Space focuses | - | the window macOS focuses | the first eligible window |
| Column order | - | discovery order | discovery order |

What no rule expresses is not preserved: a width dragged at runtime, an adjusted
stack share, an exact floating position and per-Space focus memory are lost on
restart. Arrangement structure (columns, stacks, tabs and their order) is rebuilt
from discovery order. There is no state file, no
candidate document and no import command.

A successful command accepts intent; it does not guarantee a completed native
adjustment. An edit the display never reaches follows the display instead: after
its readback grace period the authored field takes the value the window actually
shows, so retained state and the screen agree. See
[ADR 0010](adr/0010-runtime-state-rebuilt-from-rules.md) and
[ADR 0011](adr/0011-realization-outcomes-and-alignment.md).

---

## 6. Lua Scripting

The same `init.lua` can register callbacks and run actions alongside its static configuration.

All options, padding, gesture settings, and window rules documented in sections 1–5 above are available under identical names via `spool.setup{...}`. Keybindings are declared separately with `spool.bind` so they can refer directly to action functions.

In addition to static configuration, Lua scripting allows:
- **Event Hooks (`spool.on`)**: React to window creation (`window_spawned`), focus changes, or space switches with optional filter specs or regex matchers.
- **Keybindings (`spool.bind`)**: Map hotkeys to `spool.action` functions or custom Lua callbacks.
- **State Queries (`spool.query_*`)**: Read real-time window, workspace, and display layout state without round-trip shell executions.
- **Persistent State (`spool.state`)**: Store and mutate data across reloads and daemon restarts.
- **Programmatic Layout Transformations (`ws`)**: Pure layout operations (`ws:focus`, `ws:swap`, `ws:float`, `ws:shift`, `ws:view`, etc.) for custom workflows like named scratchpads.

For complete documentation, event specifications, API reference, and examples, see the **[Lua Scripting Guide](SCRIPTING.md)**.


## 7. Column Tabs (`column_tabs`)

A Column Tabs column (formerly called Deck) shows one logical window item filling
the column's window viewport at a time, with a Spool-owned bar of application
icons floating inside that column's content. The bar **takes no layout space**:
the window and column keep exactly the width they would have without a bar. Its
plate is sized from the final icon band, so a two-icon Tabs column no longer
reserves or captures an entire column edge. See
[WINDOW_POLICY.md](WINDOW_POLICY.md#column-tabs-与-native-tabsadr-0026) for the
geometry and click contract,
[ADR 0053](adr/0053-column-tabs-bar-is-content-sized-inside-column.md) for the
inside, content-sized geometry,
[ADR 0050](adr/0050-column-tabs-bar-appearance-and-interaction.md) for its
appearance and pointer interaction,
[ADR 0026](adr/0026-column-tabs-vs-native-tabs.md) for why Column Tabs and Native
Tabs are two different things, and
[ADR 0027](adr/0027-logical-window-items.md) for why a native tab group is one
logical window item rather than a column mode.

```lua
spool.setup {
  column_tabs = {
    bar_position = "right", -- right (default), left, top, or bottom; inside content
    bar_alignment = "center", -- start, center, or end along that edge
    bar_inset = 2, -- points inward from the selected content edge
    icon_size = 16, -- drawn icon edge, 6-48 points
    icon_padding = 4, -- clickable room on every side of an icon
    icon_spacing = 2, -- points between icon cells
    bar_padding = 3, -- points between the icon band and the plate
    corner_radius = 6, -- points
    background_color = "#0F0F0F8C", -- plate fill; #RRGGBB or #RRGGBBAA
    active_color = "#FFFFFF38", -- fill behind the active item's icon
    hover_color = "#FFFFFF24", -- fill behind the icon under the pointer
    pressed_color = "#FFFFFF40", -- fill behind the icon being pressed
    tooltip = true, -- show the window title on hover
  },
}
```

| Field | Type | Default | Meaning |
| :--- | :--- | :--- | :--- |
| `bar_position` | String | `"right"` | Which inside edge of the column content carries the bar. `"left"`/`"right"` produce a vertical icon flow; `"top"`/`"bottom"` produce a horizontal one. The bar never changes the column's layout width or height. |
| `bar_alignment` | String | `"center"` | Where the content-sized bar sits along that edge: `"start"`, `"center"`, or `"end"`. |
| `bar_inset` | Float (points) | `2` | Distance inward from the selected content edge. Must be finite and non-negative. |
| `icon_size` | Float (points) | `16` | One icon's drawn edge length. Accepted range 6-48. |
| `icon_padding` | Float (points) | `4` | Room on every side of the icon inside its clickable cell. The cell is `icon_size + 2 * icon_padding`; the hover, active and pressed fills use that same cell. |
| `icon_spacing` | Float (points) | `2` | Gap between adjacent clickable cells along the icon flow. Must be finite and non-negative. |
| `bar_padding` | Float (points) | `3` | Room between the icon band and the bar plate. Must be finite and non-negative. The derived plate thickness is `icon_size + 2 * icon_padding + 2 * bar_padding`. |
| `corner_radius` | Float (points) | `6` | The bar plate's corner radius. Must be non-negative. |
| `background_color` | Color | `"#0F0F0F8C"` | The plate fill. |
| `active_color` | Color | `"#FFFFFF38"` | The fill behind the column's active item. |
| `hover_color` | Color | `"#FFFFFF24"` | The fill behind the icon under the pointer. |
| `pressed_color` | Color | `"#FFFFFF40"` | The fill behind the icon the pointer is pressing. |
| `tooltip` | Boolean | `true` | Whether hovering an icon may show its window title. |

The clickable cell must be at least 16pt on each edge, and the derived plate
thickness must be at most 72pt. A configuration outside those bounds is rejected
as a whole; the previous configuration stays live. The removed geometry keys
`bar_location`, `bar_thickness`, `bar_length_ratio`, `bar_offset`, `bar_width`,
and `bar_height` are not accepted: configuration must express the bar through
its icon content and plate padding instead.

The plate's natural length is
`icon_count * (icon_size + 2 * icon_padding) + (icon_count - 1) * icon_spacing +
2 * bar_padding`. It is capped by the column edge; only then does the bar's icon
band scroll internally. The plate remains a single rectangular `NSPanel`, so the
small gaps between cells and the plate padding still belong to the panel even
though they select no item.

Appearance and pointer feedback follow one deterministic precedence per icon:
pressed, then hovered, then active. Releasing on the pressed cell selects that
item; releasing on another icon, on blank bar, or after leaving the bar selects
nothing. A successful reload repaints or resizes the Bar itself; it moves no
window, resizes no column, changes no strip scroll range, and changes no reveal
target.

## 8. Bar (`bar`)

Bar styling is part of `spool.setup`, not a separate file. See [Bar Configuration](BAR.md#configuration)
for all defaults and [config/default.lua](../config/default.lua) for the generated startup script.

```lua
spool.setup {
  options = {},
  bar = { show_workspace_labels = false },
}
```

Appearance and interaction tuning live in the same table. Every default below is
the value the Bar drew with before the key existed, so omitting them changes
nothing:

| Option | Type | Default | Description |
| :--- | :--- | :--- | :--- |
| `collapsed_icon_step` | Float (points) | `5` | Exposure between two layers of a collapsed Space's deck; range 1-24. The deck lane is `(layers - 1) * step + icon_size` wide. |
| `toolbar_icon_scale` | Float | `0.62` | Mission Control / Show Desktop symbol size as a fraction of the button width; range 0.3-1.0, floored at an 11pt symbol and never larger than the button. |
| `hover_color` | Colour | `"#FFFFFF24"` | Wash behind the icon under the pointer. |
| `hover_corner_radius` | Float (points) | `6` | Corner radius of that wash; range 0-20. |
| `press_scale` | Float | `0.86` | Scale a held press shrinks a window icon to; range 0.5-1.0. |
| `selection_fill_opacity` | Float | `0.35` | Share of `selection_color`'s alpha the moving focus fill keeps; range 0-1. The outline and indicator keep all of it. |
| `tooltip_delay_ms` | Integer (ms) | `300` | Hover hold before the title tooltip appears; range 0-5000. `0` is immediate. |
| `tooltip_background_color` | Colour | `"#000000C7"` | Tooltip panel fill. |
| `tooltip_foreground_color` | Colour | `"#FFFFFF"` | Tooltip text colour. |
| `tooltip_corner_radius` | Float (points) | `6` | Tooltip corner radius; range 0-20. |
| `workspace_label_min_width` | Float (points) | `24` | Narrowest a Space label may be; range 0-200. |
| `workspace_label_max_width` | Float (points) | `120` | Widest a Space label may be; range 0-400, and never below the floor. |

Colours accept `#RRGGBB` or `#RRGGBBAA`. A malformed colour or an out-of-range
number rejects the whole candidate configuration, so a failed edit keeps the
configuration you were already running; `bar` never half-applies. Unknown keys
also reject the whole candidate. A successful reload may change the Bar panel's
own size or placement when a Bar-layout input changes, including `icon_size`,
`vertical_padding`, `horizontal_padding`, `workspace_spacing`,
`window_spacing`, `show_workspace_labels`, `label_font_size`, the workspace
label width bounds, `show_mission_control`, `show_desktop`,
`collapse_inactive_spaces`, `collapsed_icon_step`, or `notch_side`; it may also
move the toolbar group with the Bar. It never moves or resizes any desktop
window, column, or Column Tabs content, and changes no window scroll range or
reveal target.
See [Bar Configuration](BAR.md#configuration) for the full inventory, including
the explicitly deprecated keys an older `init.lua` may still contain.
