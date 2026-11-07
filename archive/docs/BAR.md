# Built-in Bar

Spool renders one native AppKit Bar per physical display from the same Bevy
world that owns window layout. It is part of the `spool` process; there is no
`spool-bar` executable, socket client, or separate LaunchAgent.

## Presentation

Each Space shows its own retained focus selection, including background Spaces.
Selected icons use the same highlight in every Space; the Space's active marker
separately identifies global activity. A collapsed Space places its selected icon
at the front of the icon deck without reordering its expanded layout. Closing or
minimizing the selection falls back to the most recently used available window
in that Space; an empty history leaves no selection. Temporary AX unavailability
does not erase the retained choice. These indications do not request native
focus or assert that several windows receive keyboard input simultaneously.

The Bar is a floating pill centred over the menu bar on each display: as tall
as the menu bar, flush with the screen top, and exactly as wide as its content
plus 4pt of chrome a side. It never takes over the menu-bar band, so the Apple
menu, application menus and status items on either side stay usable. It draws
its content on a menu-material blur backdrop, so the pill reads as a piece of
the menu bar it floats over.
The fixed Mission Control / Show Desktop buttons and the Spaces are one group,
and the pill wraps that group: a display without a notch centres the whole
group in the pill, and a notched display puts it either side of the notch with
both halves hugging it. What they hug is the notch plus one horizontal padding
a side (`BarSurface::keep_out`): the notch is a hole in the hardware, so a lane
that kept clear of the notch alone would draw icons on pixels that do not
exist. On a notched display the group is split by count, with the fixed
buttons counting as one item, so the notch takes the first `ceil((n + 1) / 2)`
items on its left and the rest on its right; `notch_side = "left"` or
`"right"` keeps every Space on one side instead. The pill sits where both lanes
fit without squeezing (a few points off the screen's exact centre when the
toolbar side is heavier); a pill too wide for its display stays centred and its
lanes scroll instead. Spaces remain in native order
and none is ever split across the notch. Creation, deletion or native
reordering recomputes the split; window counts and focus never do. Clipped
content has no hit or drop targets.
This is still a nonactivating panel, not an
`NSStatusItem`: macOS does not reserve horizontal space for it among application
menus and status items, which is why the Bar floats over the band's centre
instead of taking space in it.

One **sliver** is all that stays on screen once the pill has left: the pill's
full width, 2pt tall, glued to the screen's top edge. It is filled like the Bar
itself — menu-material glass plus `background_color`, with `border_color` and
`border_width` around it — and as the Bar leaves, black ramps in on the same
formula the Bar's own shape uses, so the resting sliver is opaque black. It does
not move, grow, or change colour on hover (see below): touching it — anywhere
along its full width, including the invisible stretch in front of the camera
housing — brings the pill straight back.

The panel is `Stationary` to the window server: Mission Control, Exposé and Show
Desktop must not move or scale it. Without that flag the window server scales the
panel to a point while either mode is up — measurably, the panel's WindowServer
bounds collapse to 1x1 — and the Bar disappears until the mode ends. Apple's
guide makes the choice exclusive: the `Transient` flag the Bar used to set means
"float in Spaces and be hidden in Exposé", which is exactly the wrong half, and
`CanJoinAllSpaces` already asks for the other half.

The panel window is therefore exactly the pill: content width plus chrome,
menu-bar height, and nothing else — there is no handle overhang below it any
more. Its frame never moves; only what is drawn inside it slides.

- Every native Space on the display is listed in its current macOS order.
- Each Space is clickable over its full height, including the blank padding
  above and below icons. Its background leaves 3pt gaps at the top and bottom,
  exposing the menu bar through the default transparent panel. Active Spaces use
  a subtle blue tint; others use neutral gray. Window icons retain their focus/drag behavior. The toolbar, inter-Space
  gaps, and the notch lanes are not Space-switch targets.
- The visible Space is expanded. Tiled windows are grouped by layout column;
  columns run left to right. Multi-window columns use vertically overlapping
  icons inside a single fixed-height lane, so stacks never increase Bar height.
  Lower members paint behind upper members by default; the focused member
  paints last, above its siblings, without changing layout/window order.
- Floating windows appear after the tiled columns with an overlapping-window
  symbol badge.
- By default every Space shows its columns at the width those columns need,
  whether or not macOS is showing it: the Space you are on is where focus and the
  newest layout live, but the others stay just as readable — none of their icons
  are traded away for a narrower slot — and a window in one can be clicked or
  dragged like any other (see Interaction). Set
  `bar.collapse_inactive_spaces = true` to shrink the Spaces you are not on into
  a compact deck instead.
- A collapsed Space shows up to four application icons as a compact deck, with
  `bar.collapsed_icon_step` points exposed per layer (5 by default), without
  added backing plates or icon outlines. The first
  window in layout order is the front card; rendering proceeds back to front.
  All collapsed icons use the normal icon size and share one horizontal lane,
  including members of Stack and Tabs columns. Collapse/expansion interpolates
  between this uniform deck and the expanded column geometry. Single and floating
  icons retain their size and Y position; icons beyond the four-card limit fade
  without moving vertically, including when a transition is interrupted.
- Empty Spaces use a full-size outlined placeholder in the content region,
  never a synthetic application icon. Native fullscreen status is indicated only
  by a small bottom-right expand-arrows badge on window icons, in both expanded
  and collapsed views and with labels hidden. Space labels have no fullscreen
  symbol or extra reserved width. Fullscreen status never adds a Space outline or selection
  color; the existing active-Space and focused-window accents remain independent.
- The exact focused window has a moving accent fill, outline and bottom
  indicator; the fill keeps `selection_fill_opacity` of `selection_color`'s
  alpha (35% by default) while the outline and indicator keep all of it. The
  indicator paints above icon decks so backing plates cannot hide selection.
- Space labels are centered horizontally and vertically and always use the
  one-based numeric Space ordinal. The old `[workspace_labels]` name mapping
  is no longer supported; existing entries are ignored rather than producing
  a mixture of letters and numbers.
- Expansion, icon movement, the collapse and focus
  transitions all share one 240ms ease-out policy in `src/bar/motion.rs`
  (`motion::DURATION` and `motion::ease_out`). Nothing in the Bar overshoots: the Bar leaves through the
  screen's top edge, so a curve that passed its target would push the chrome past
  the edge it is coming to rest on. Interrupted transitions begin at the last
  presented frame, and repeated snapshots do not restart motion. Content is
  clipped to its Space and to the pill it rides on, so it leaves with the Bar.
- The sliver answers the pointer by expanding the pill, never by changing
  colour or shape: the drawn chrome is 2pt tall and so is the invisible catch
  strip (`SLIVER_HEIGHT` / `strip_hit_rect` in `src/bar/placement.rs`), which
  spans the display's full width. Visible and hittable coincide on purpose: the
  thinnest strip that never leaves a visible pixel unresponsive, so hovering
  can never drop the pointer out of hover and flip the Bar back and forth every
  frame. Outside the pill the strip draws nothing at all.
- The toolbar button under the pointer keeps the other hover language: a
  repeating 1.8s ease-in-out wash of translucent white over the button's own
  shape, between 0.07 and 0.17 layer opacity. It is a Core Animation layer rather
  than per-frame drawing, because pulsing it from the frame loop would mean
  running the whole ECS at refresh rate, which costs about 45% of a core to
  animate a highlight.

### Tuning the feel

`examples/bar_handbar_prototype` (throwaway, with a copy in the working tree)
carries the current shape and motion exploration: both display kinds, both
states, a scrubber that freezes the slide at any progress, and the retired
alternatives it was picked over. `examples/bar_polish_prototype` and
`examples/bar_collapse_prototype` (kept on the throwaway `prototype/bar-polish`
and `prototype/bar-collapse` branches) explored the capsule and tab shapes this
design replaced; their settings no longer map onto any constant.

The shape the prototype settled on lives in `src/bar/placement.rs`: a pill
sized by `BarLayout::pill_content` (the unsqueezed group — full content for the
active Space, minimums for the rest — plus the notch keep-out gap when the
hardware has one) with `PILL_SIDE_PADDING` (4pt) of chrome a side, and a static
2pt sliver with a 10pt hit zone. Neither width is configurable: both follow the
content, and a notched display balances the lanes around the Notch instead.
- Every Space keeps a slot: the strip never scrolls, and no Space is dropped to
  make room. The focused Space takes whatever the others leave, up to its own
  content width; the rest keep the width what they show needs — a collapsed Space
  its whole deck, a Space drawing its columns every column's width — so not
  collapsing a Space never costs it an icon. The Space macOS is showing is the one
  with a floor of a label and one icon, because it is the one that can scroll
  without hiding something the user asked to see. When even those widths do not
  fit, every Space takes an equal share.
- A Space whose icons do not fit its slot scrolls inside the slot: the icons
  slide under the label, the label and the slot stay where they are, and
  scrolling one Space never moves another. Scrolling is bound to the Space under
  the pointer and clamped to that Space's real overflow, so an unscrollable
  Space ignores the wheel. Icons scrolled out of the slot are clipped, and hit
  testing follows: nothing can be clicked through a neighbouring slot.

## Interaction

- Hovering a window icon pads it with a wash of `hover_color` (a translucent
  white by default) rounded to `hover_corner_radius`; holding the hover for
  `tooltip_delay_ms` (300ms by default) names it in a tooltip
  (`App — window title`) hung below the pill, filled with
  `tooltip_background_color` and lettered in `tooltip_foreground_color`.
  Hovering a Space lane names the lane instead (`Space N — click to
  switch`); lanes never wash. Passing over stays silent: the hold restarts on
  every target change, and dragging, collapsing, or the overview takes the
  tooltip away. A zero hold shows the tooltip on the first frame the pointer
  rests anywhere.
- A held press shrinks the window icon to `press_scale` around its centre (86%
  by default) until the release, the drag, or the cancellation takes it away; an
  active drag replaces the shrink with its preview. Space lanes do not shrink:
  their switch is the feedback.
- Two fixed icon buttons lead the group and open Mission Control and toggle Show
  Desktop. Their symbols are drawn at `toolbar_icon_scale` of the button's own
  width, never below 11pt and never larger than the button. Native buttons
  provide hover tooltips and click feedback without taking keyboard focus. Their
  hover wash breathes while the pointer is on them, and their momentary press-in
  is the native button's own. The Space strip scrolls and clips independently to
  their right; neither button is a window-drag target, and both move with the
  group they lead. They also work in observe-only Space mode.
- Both buttons dispatch the shared `Action::MissionControl` / `Action::ShowDesktop`
  through the same command handler and WindowManager API as CLI and keybindings.
  Mission Control submits the system app bundle to Launch Services with
  `/usr/bin/open -n`. That docklet reads its mode from `atoi(argv[1])` and falls
  back to Mission Control when it has no argument, and Launch Services does not
  deliver `--args` to it, so Show Desktop is requested by posting the system's
  Show Desktop shortcut (`F11` with the secondary-fn flag) at the HID event tap:
  the bundle cannot be asked for that mode. The launch request is reaped off the
  UI thread and failures are logged. Request acceptance does not establish
  completion: Dock notifications remain authoritative for overview entry/exit.
  The docklet's mode argument and the shortcut binding are macOS implementation
  The platform submits the system app bundle to Launch Services with `/usr/bin/open -n`
  and the corresponding mode; it never directly executes the AMFI-restricted
  bundle binary. No shell or synthesized keyboard shortcuts are used. The launch
  request is reaped off the UI thread and failures are logged. Request acceptance
  does not establish completion: Dock notifications remain authoritative for
  overview entry/exit. Mode arguments are macOS implementation details, not a
  public API contract.
- Click a window icon to focus that exact window. A window in a Space macOS is
  not showing is focused by going to it: the Space switch is submitted first and
  the window is focused once its Space is up, because focusing a window whose
  Space is not on screen does not stick. Both halves are one command,
  `window focus-in-space <window-id> <space-id>`, so a keybinding or script can
  ask for the same thing.
- A request for a window that has since moved to another Space is refused rather
  than obeyed: an unasked-for Space switch is worse than nothing happening.
- Click a collapsed Space to focus it when native Space control is available: a
  deck shows what is in a Space, it is not a set of separate targets.
- Drag any tiled icon to move its complete column, from any Space that draws its
  windows. Dropping between columns reorders the column; dropping on another user
  Space moves the whole column while preserving stack/tab structure and member
  order.
- Drag a floating icon within its Space to reorder the floating icon lane. Drop
  it on another user Space to move that window alone.
- After a 4px drag threshold, a translucent application-icon preview follows
  the pointer with its original grab offset. Tiled columns keep every member's
  overlapping geometry and paint order; floating windows preview individually.
  The preview uses a nonactivating, mouse-transparent panel and stays inside
  the gesture's owning display, including when the pointer leaves the Bar.
- Valid insertion targets animate neighboring icons out of the reserved slot.
  Hovering another user Space temporarily expands its Bar presentation and
  previews the append operation without changing native Space focus or layout.
  The opened slot and its activation region remain stable during animation.
- Preview and release use one drop target. Leaving the Bar or losing a valid
  source/target clears the insertion preview; invalid drops issue no command.
  Mouse release, cancellation and lost-button cleanup remove the drag panel.
- During animation, hit testing follows presented geometry but uses current
  target identities. Departed, fading-out windows cannot receive actions.

Space focus and window moves follow the existing
`experimental_space_control` capability. The Bar still renders in observe-only
mode when those private operations are unavailable.

The same overview actions are available outside the Bar:

```sh
spool mission-control
spool show-desktop
spool bar toggle-collapse
```

Lua configuration and client scripts can use `spool.action.mission_control()`,
`spool.action.show_desktop()` and `spool.action.bar.toggle_collapse()`. They can
also be passed as functions to `spool.bind`; `spool.bind("alt+shift+space",
spool.action.bar.toggle_collapse)` is the usual way to reach the collapsed Bar
from the keyboard.

## Collapse

The Bar floats over the system menu bar's centre while expanded, so collapsing
is how that centre is handed back. Collapsing is runtime-only presentation
state: it is never written to disk, and with the shipped `auto_hide = true`
every Bar starts collapsed — the sliver is the resting state, not the pill.

- Collapsing slides the whole pill — content and glass — up out of the screen
  through the display's top edge, over the shared 240ms ease-out. The 2pt
  sliver is what stays behind: the pill's full width at the screen's top edge,
  on every display, notch or not.
- Slamming the pointer anywhere along the top edge brings the pill straight
  back with no reveal click: the invisible catch strip spans the display's
  full width, exactly sliver-tall, while only the pill-width sliver segment is
  ever drawn — outside the pill the strip stays completely transparent and
  every click still belongs to the menu bar.
- Hiding runs on one countdown everything shares: every expansion arms it for
  3 seconds, the pointer being on the pill suspends it, leaving re-arms it,
  and parking on the top edge holds it. A summoned pill with the pointer
  elsewhere therefore still puts itself away instead of waiting for a visit
  that may never come; the hotkey hides at once instead. With `auto_hide =
  false` the pill stays up until the toggle puts it away.
- With `reveal_on_focus_change = true` (the default, and only with autohide
  on), every settled Space switch and window-focus change brings the pill back
  on the display it happened on, and shares the one hide countdown below.
  Attention arrives as `AttentionTransition` events (old state and new state,
  per display) published raw by the core — flicker included — and each display
  holds newcomers in a settle gate past menu-click flaps: a round trip back to
  the baseline clears silently, and only a switch still standing after 350ms
  reveals. Snapshot-free by construction, so native switches no Spool command
  ever saw still reveal; hovering, pressing, or toggling in between hands the
  pill back to pointer and hotkey ownership. Set it `false` and focus changes
  stay silent.
- The sliver's fill follows the Bar's: menu-material glass plus the configured
  `background_color`, with the configured border around it. The Bar's own
  configured background colour defaults to fully transparent, because expanded
  its look *is* the blur behind it; as the Bar leaves, opaque black ramps in
  where that blur has gone and the configured colour is laid over it, so the
  resting sliver is solid black.
- The **window never moves**. The panel is exactly the pill for its whole life,
  and only what is drawn inside it slides:
  that is what keeps the transition smooth, because moving and resizing a
  blurred window every frame makes the window server re-blur it every frame. The
  blur is masked to the moving chrome rather than faded, so the glass leaves with
  the Bar instead of lingering over the desktop below it. An interrupted slide
  restarts from the frame on screen.
- The panel is ours only where the pointer is on the Bar's own chrome — the pill
  while it is there, the sliver's hit zone while collapsed — and ignores mouse events everywhere
  else. So the Apple menu, application menus and status items under a collapsed
  Bar keep working: pointing at them
  hands the click to whatever is underneath before it can be swallowed. The one
  exception is the hit zone's lower 8pt, which reaches into the menu bar and
  answers to the Bar first while collapsed.
- Everything the Bar does not cover while collapsed is the normal macOS menu
  bar, so the Apple menu, application menus and status items work as usual.
- `spool.action.bar.toggle_collapse` acts on the display that owns the active
  Space, leaving other displays alone. It is the same command the CLI
  (`spool bar toggle-collapse`), scripts, and `spool.bind` reach: there is no
  shipped default chord — bind your own, e.g. `spool.bind("alt+shift+space",
  spool.action.bar.toggle_collapse)`.

The biggest known risk is the sliver's discoverability — 2pt of glass on a
light menu bar is easy to miss. If it proves unfindable in practice, the way out
is a reveal aid (never a return to the full band): see ADR 0018.

## Window Identity

The Bar has a read-only ECS projection separate from the operational window
query. Inactive Spaces retain tracked application icons when macOS temporarily
withdraws their accessibility surfaces. Tiled membership comes from each
Space's retained `LayoutStrip`; floating membership is observed for every
native Space and filtered through tracked ECS identities. Cached application
identity supplies icons without accessing withdrawn AX windows.

This does not relax focus or movement availability checks. Confirmed window
destruction removes the tracked identity and its icon; the Bar does not retain
a separate last-known snapshot of closed windows.

Application discovery merges `AXWindows`, `AXFocusedWindow` and `AXMainWindow`,
deduplicating identical AX endpoints. Some apps publish an empty `AXWindows`
list while their fullscreen Space is inactive but still publish its focused or
main window. All three sources pass the same identity and admission checks;
startup, lifecycle reconciliation and ownership checks use this same inventory.
A failed `AXWindows` read remains unknown, not a complete empty inventory.

Cold-start discovery can leave a native surface without a tracked AX identity
after the bounded startup scan. Such surfaces remain discovery candidates, not
Bar icons. Native membership, a known application bundle, and visible geometry
alone do not establish an operable window. The Bar does not discover independent
read-only icons or activate an application as a substitute for window focus.

Once normal AX discovery admits the window, its tracked identity supplies both
the Bar icon and its operational layout role. A Space with no tracked windows
uses the empty placeholder, including before fullscreen-window discovery.
Already tracked hidden, minimized, or temporarily withdrawn windows retain their
existing lifecycle and restoration policy. A retained identity confirmed no
longer presented loses its icon and tile slot through the shared lifecycle state.
The renderer performs no extra AX scans.

## Configuration

The Bar uses the `bar` section in the active `init.lua`. Merge it into the same
`spool.setup` call as window-manager settings; a second setup call replaces the
whole configuration. The [default Lua configuration](../config/default.lua)
contains every Bar setting:

```lua
-- Spool configuration. Changes are hot-reloaded on save.
spool.setup {
  options = {},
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
    corner_radius = 9,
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
    auto_hide = true, -- slide the pill away when the pointer leaves it.
    reveal_on_focus_change = true, -- show the pill on Space/window switches.
    collapse_inactive_spaces = false, -- false keeps Spaces you are not on at the
                                      -- width their columns need (one icon per
                                      -- window); true shrinks them into a compact
                                      -- deck of up to four icons instead.
    -- Appearance tuning; every default is the value the Bar drew with before
    -- these keys existed.
    collapsed_icon_step = 5, -- points between two deck layers; 1-24.
    toolbar_icon_scale = 0.62, -- toolbar symbol size / button width; 0.3-1.0.
    hover_color = "#FFFFFF24", -- wash behind the icon under the pointer.
    hover_corner_radius = 6, -- points; 0-20.
    press_scale = 0.86, -- held press shrinks the icon to this scale; 0.5-1.0.
    selection_fill_opacity = 0.35, -- focus fill's share of selection_color's
                                   -- alpha; 0-1.
    tooltip_delay_ms = 300, -- hover hold before the title tooltip; 0-5000.
    tooltip_background_color = "#000000C7",
    tooltip_foreground_color = "#FFFFFF",
    tooltip_corner_radius = 6, -- points; 0-20.
    workspace_label_min_width = 24, -- points; 0-200.
    workspace_label_max_width = 120, -- points; 0-400, and never below the floor.
  },
}
```

Set `bar.show_workspace_labels = false` to hide numeric Space labels. Changes
reload with the rest of Lua configuration; invalid edits preserve the last
working settings. Removing the `bar` section restores defaults. There is no
separate Bar config file or file polling in the renderer.


| Option | Default | Behavior |
| --- | --- | --- |
| `notch_side` | `"balanced"` | How the Space group is placed around the notch. `"balanced"` splits it by count, `"left"` / `"right"` keep it on that side. |
| `icon_size` | `0` | Auto fit up to 20pt, or an explicit point size. Smaller icons stay vertically centered without reducing Bar height. |
| `label_font_size` | `11` | Numeric label size (8-20pt); text is also bounded by its actual icon lane. |
| `foreground_color` | `"auto"` | System appearance's label color, or an RGB/RGBA hex color for labels and toolbar symbols. |
| `inactive_workspace_color` | `"#80808026"` | Neutral background for inactive Space groups. |
| `workspace_corner_radius` | `4` | Space-background corner radius (0-8pt). |
| `show_mission_control` | `true` | Show the Mission Control button. |
| `show_desktop` | `true` | Show the Show Desktop button. Hidden buttons release their width. |
| `auto_hide` | `true` | Slide the pill up out of the screen when the pointer leaves it, leaving the 2pt sliver. `false` keeps the pill up until the toggle puts it away. |
| `reveal_on_focus_change` | `true` | Bring the pill back on every Space switch and window-focus change, and put an idle pill away again after 3 seconds. Needs `auto_hide`; hovering, pressing, or toggling takes over. |
| `corner_radius` | `9` | The pill's (and sliver's) bottom corners. The top edge is glued to the screen top and never rounds. |
| `collapse_inactive_spaces` | `false` | `true` shrinks the Spaces macOS is not showing into a compact deck of up to four icons each. `false` draws every Space's columns, each at the width it needs, so no icon of an inactive Space is traded away for a narrower slot and a window in any of them can be clicked or dragged. |
| `collapsed_icon_step` | `5` | Points of exposure between two layers of a collapsed Space's deck, 1-24. The deck lane is `(layers - 1) * step + icon_size` wide, so the default reproduces the shipped deck exactly. It changes what a collapsed Space draws, never a window. |
| `toolbar_icon_scale` | `0.62` | Toolbar symbol point size as a fraction of the button's own width, 0.3-1.0. The symbol is never drawn below 11pt or larger than the button, so a scale below about `11 / button_width` draws the same 11pt symbol. |
| `hover_color` | `"#FFFFFF24"` | The wash behind the icon under the pointer. The 8-bit spelling of the shipped 14% white. |
| `hover_corner_radius` | `6` | Corner radius of that wash in points, 0-20. `0` draws a square wash. |
| `press_scale` | `0.86` | Scale a held press shrinks a window icon to around its centre, 0.5-1.0. Space lanes never shrink; their switch is the feedback. |
| `selection_fill_opacity` | `0.35` | How much of `selection_color`'s alpha the moving focus fill keeps, 0-1. The outline and the bottom indicator keep the full colour, so `0` leaves a hollow selection. |
| `tooltip_delay_ms` | `300` | Hover hold, in milliseconds, before the title tooltip appears, 0-5000. `0` shows it on the first frame the pointer rests on a target. The hold restarts on every target change. |
| `tooltip_background_color` | `"#000000C7"` | Tooltip panel fill. The 8-bit spelling of the shipped 78% black. |
| `tooltip_foreground_color` | `"#FFFFFF"` | Tooltip text colour. |
| `tooltip_corner_radius` | `6` | Tooltip panel corner radius in points, 0-20. |
| `workspace_label_min_width` | `24` | Narrowest a Space label may be, in points, 0-200. Also the width a label reserves before any text is measured. |
| `workspace_label_max_width` | `120` | Widest a Space label may be, in points, 0-400, and never below `workspace_label_min_width`. |

The Bar is a content-sized pill: its width follows what it shows, so the pill's
own geometry is not configurable. The pill's
height is one authoritative value per display, resolved by the ECS from the
system menubar reading, the Cocoa `frame − visibleFrame` top inset, the
safe-area top (the Notch), and the configured override; the Bar reads that value
by display id and only falls back to its own native observation when the ECS
has no display for it. `[18, 64]` is the Bar's *drawing* envelope, not the pill:
the layout uses the exact value, and a value outside the envelope is drawn at the
envelope's edge and logged as a split. `bar.corner_radius` rounds the pill's own
bottom corners. `bar.height` is the retired band key and `bar.handle_height` /
`bar.handle_radius` are the retired handle keys. `embed_in_menu_bar`,
`top_offset`, `max_width`, `screen_padding` and the old `workspace_labels` mapping
are also retained as explicitly deprecated fields: their values are ignored, but
their presence still loads from an older `init.lua`. Every other unknown key in
`bar` is an error, so a misspelled new key rejects the whole candidate instead
of silently leaving its default in place.

Existing spacing, background/border, shadow, selection colour, focus ring and
label-visibility settings remain available. All lengths use logical points, not
physical Retina pixels. Non-finite numeric values reject the reload.

The three tuning colours are parsed once, while the table is deserialized, from
`#RRGGBB` or `#RRGGBBAA`; a malformed colour rejects the whole candidate
configuration and the previous one stays live, exactly as a malformed
`column_tabs` colour does. Every other new key is range-checked at load: a value
outside its documented range is an error, not a silent clamp, so a typo cannot
quietly leave the Bar at its default. Only the deprecated fields listed above
are accepted without effect; all other unknown keys reject the candidate.

A reload may resize or reposition the Bar panel, its labels and icons, or its
toolbar group when a layout input changes: `icon_size`, `vertical_padding`,
`horizontal_padding`, `workspace_spacing`, `window_spacing`,
`show_workspace_labels`, `label_font_size`, the label width bounds,
`show_mission_control`, `show_desktop`, `collapse_inactive_spaces`,
`collapsed_icon_step` for a Space drawn as a deck, or `notch_side` placement.
`label_font_size` affects both the drawn text and AppKit's measured label lane,
while `vertical_padding` constrains the auto-sized icon when `icon_size = 0`;
both measurements feed the content-sized pill. It never moves or resizes a
desktop window, a column, or Column Tabs content, and changes no window scroll
range or reveal target. The purely painted values, tooltip timing and colours,
and the toolbar scale reach the drawing code through the same frame the Bar
already publishes. Changing only the toolbar scale re-derives the symbol
without moving its button.

## Validation Boundary

Pure tests cover top-edge placement for 22/24/37pt menu bars, content-sized
pill centring and screen clamping, sliver geometry and its taller hit zone,
autohide expand/collapse edges, lane balancing around the notch, display offsets,
notch bounds, explicit-height clamping, icon centering, toolbar width reclamation,
and atomic clip changes when controls or display height change. They also cover fixed-height stack geometry, focus promotion, numeric labels,
deck paint order and exposed regions, the configured deck exposure step,
label-width removal,
empty-content geometry, interrupted motion, per-frame clipping and animated
hit targets. ECS projection tests also cover inactive and fullscreen Spaces,
withdrawn accessibility surfaces, inactive floating windows, Space switching,
and confirmed-close cleanup while preserving operation guards.
Drag tests cover pointer/grab-offset geometry, display bounds, animated slot
stability, whole-column and floating previews, command agreement, and the real
mouse-event state path through release and cancellation. They do not create
live native panels or operate the user's windows.
Additional tests cover borderless, uniformly sized and aligned collapsed icons,
interrupted transitions between collapsed and expanded stack geometry, unchanged
single-window vertical geometry, exclusion of unresolved native surfaces until
AX discovery, floating icon/focus agreement after identity recovery, inventory
failures, and preservation of tracked identities on inactive Spaces.

The Bar's coordination is covered behind the surface seam by `RecordingSurface`,
an in-memory `BarSurface` that records every effect and replays queued
`BarInput`. Those tests exercise per-display `Bar::update` coordination and
panel ensure/remove, `toggle_collapse` targeting the active display only, the
input-to-action mapping (press/release, scroll, cancel, toolbar activate) and
per-display routing, and the toolbar, button-highlight and drag-preview effects.
They never render. The appearance seam is covered by pure tests instead: the
defaults reproduce the shipped wash, focus fill, press scale and tooltip style,
configured values reach the render frame, a zero tooltip hold shows at once, and
a reloaded appearance leaves the panel frame untouched. The visual and native
half still requires desktop acceptance: what CoreGraphics draws (chrome, icons,
blur, the configured wash and tooltip colours), the `NSButton`
toolbar and its tooltips, real mouse-event routing and the panel's click-through
to the menu bar underneath, the `Stationary` window behaviour, multi-display
arrangements, live Space switching, drag gestures and the subjective
animation/style review. Unit tests are not a substitute for that inspection.
