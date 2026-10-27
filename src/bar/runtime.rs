//! The Bar's decisions, separated from the `AppKit` effects that realise them.
//!
//! [`Bar`] owns the per-display interaction state ([`ViewState`]) and the
//! update/animate/collapse coordination. Everything it needs from the machine
//! arrives as data through [`BarSurface`], which the `AppKit` adapter satisfies;
//! everything it asks the machine to do leaves through the same port. See
//! [ADR 0008](../../docs/adr/0008-bar-surface-seam.md).

use std::collections::{HashMap, HashSet};
use std::time::Instant;

use spool_shared_types::commands::Action;
use tracing::warn;

use super::drag::{BarDrag, DRAG_RELEASE_GRACE, DropTarget};
use super::layout::{
    BarLayout, BarMetrics, BarSurfaceGeometry, ItemKind, Rect, space_at, window_at,
};
use super::model::{BarDisplay, BarSnapshot, PresentationKey};
use super::motion::{BarMotion, EasedProgress, Presentation, VisualItem};
use super::placement;
use super::preferences::BarPreferences;
use super::toolbar::{self, ToolbarButton};
use crate::ecs::attention::{Attention, AttentionTransition, SettleGate};

/// The one auto-hide countdown everything shares: summon the pill by any
/// means (strip, sliver, hotkey, reveal) and it puts itself away this long
/// after the pointer last left it — long enough to travel across the screen
/// to the bar, short enough that the menu bar's centre is handed back on its
/// own. The pointer being on the pill suspends it; the hotkey hides at once.
const HIDE_DELAY: std::time::Duration = std::time::Duration::from_secs(3);

/// How long a newcomer must hold still in the settle gate before it counts as
/// a real switch: menu clicks flap away and back faster than this. Bar policy,
/// not core truth — the core publishes every flap raw.
const ATTENTION_SETTLE: std::time::Duration = std::time::Duration::from_millis(350);

/// What the pointer can rest on in the strip: a window icon or a Space lane.
/// Toolbar buttons track separately (`hover_button`): they are native buttons
/// with their own highlight and tooltip.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum HoverItem {
    Window(PresentationKey),
    Space(u64),
}

/// A tooltip the view should draw: its text and the viewport rect it names,
/// centred underneath.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct TooltipPayload {
    pub text: String,
    pub anchor: Rect,
}

/// Which interactions this Bar's capabilities allow.
#[derive(Clone, Copy, Debug)]
pub(crate) struct BarCapabilities {
    pub focus_spaces: bool,
    pub move_windows: bool,
    /// Whether a system overview owns the menu-bar band this frame.
    pub overview_active: bool,
}

/// The geometry the adapter read for one display, in `AppKit` coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct BarScreenGeometry {
    pub frame: Rect,
    pub visible_frame: Rect,
    pub safe_area_top: f64,
    pub menu_bar_thickness: f64,
    pub notch_left: Rect,
    pub notch_right: Rect,
    /// The widest label the adapter measured among this display's Spaces.
    pub label_width: f64,
}

/// Pointer and queued-input snapshot, taken at the adapter edge once a frame.
#[derive(Clone, Debug, Default)]
pub(crate) struct BarPoll {
    pub pointer: (f64, f64),
    pub mouse_button_down: bool,
    pub inputs: Vec<BarInput>,
}

/// One translated `AppKit` interaction, queued by the adapter and applied by
/// [`Bar::animate`]. The display it belongs to travels with it, so a secondary
/// display's Bar never routes through the active one.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum BarInput {
    Press {
        display_id: u32,
        point: (f64, f64),
    },
    Drag {
        display_id: u32,
        point: (f64, f64),
    },
    Release {
        display_id: u32,
        point: (f64, f64),
    },
    Scroll {
        display_id: u32,
        point: (f64, f64),
        delta: f64,
    },
    Cancel {
        display_id: u32,
    },
    Activate {
        display_id: u32,
        action: Action,
    },
}

impl BarInput {
    fn display_id(&self) -> u32 {
        match self {
            BarInput::Press { display_id, .. }
            | BarInput::Drag { display_id, .. }
            | BarInput::Release { display_id, .. }
            | BarInput::Scroll { display_id, .. }
            | BarInput::Cancel { display_id }
            | BarInput::Activate { display_id, .. } => *display_id,
        }
    }
}

/// Which strip item a point names: a window icon first, else the Space lane
/// it sits on. Drop slots never hover: they only exist mid-drag.
fn hover_item_at(layout: &BarLayout, point: (f64, f64)) -> Option<HoverItem> {
    if let Some(item) = window_at(layout, point)
        && let ItemKind::Window { key, .. } = item.kind
    {
        return Some(HoverItem::Window(key));
    }
    space_at(layout, point).map(HoverItem::Space)
}

/// What the Bar decided, on its way back out to the action bus.
#[derive(Debug, Default)]
pub(crate) struct BarOutcome {
    pub actions: Vec<Action>,
}

/// A live drag's floating preview: where it sits and what it shows.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct DragPreview {
    pub rect: Rect,
    pub items: Vec<VisualItem>,
}

/// Everything the view needs to draw one Bar, with no state of its own.
#[derive(Clone, Debug)]
pub(crate) struct RenderFrame {
    pub presentation: Presentation,
    pub preferences: BarPreferences,
    pub band: Rect,
    pub handle: Rect,
    pub chrome_progress: f64,
    pub drag: Option<BarDrag>,
    /// The wash behind the hovered icon, in presented coordinates.
    pub hover_wash: Option<Rect>,
    /// The pressed icon, drawn shrunk, in presented coordinates.
    pub press_shrink: Option<Rect>,
    /// The tooltip naming the hovered item and the rect it hangs under.
    pub tooltip: Option<TooltipPayload>,
}

/// The seam. The pure [`Bar`] never reaches past this interface. It is
/// main-thread-only, matching the `NonSend` resource that owns it, so it must
/// not require `Send + Sync`.
pub(crate) trait BarSurface {
    /// Read one display's screen geometry, including a measured label width.
    fn screen_geometry(
        &self,
        display: &BarDisplay,
        preferences: &BarPreferences,
    ) -> Option<BarScreenGeometry>;

    /// Drain queued interactions and read the pointer this frame.
    fn poll(&mut self) -> BarPoll;

    /// Whether the pointer is on some Bar panel's own chrome.
    fn pointer_is_on_chrome(&self) -> bool;

    /// Create or reconcile the panel for a display.
    fn ensure_panel(&mut self, display_id: u32, preferences: &BarPreferences, frame: Rect);

    /// Close and forget a display's panel.
    fn remove_panel(&mut self, display_id: u32);

    /// Draw one Bar.
    fn present(&mut self, display_id: u32, frame: &RenderFrame);

    /// Let clicks through everywhere the Bar is not drawn.
    fn set_interactive(&mut self, display_id: u32, interactive: bool);

    /// Reconcile the toolbar buttons to exactly this list.
    fn sync_toolbar(
        &mut self,
        display_id: u32,
        preferences: &BarPreferences,
        origin: f64,
        slide: f64,
        buttons: &[ToolbarButton],
        hidden: bool,
    );

    /// Hide or restore every Bar panel because the system overview owns the band.
    ///
    /// Mission Control draws its own Spaces strip across the whole menu-bar
    /// band and takes clicks there, so a Bar drawn over it is a control the user
    /// can see but cannot use: a click aimed at its toolbar button lands on
    /// whichever Space thumbnail lies behind it. Leaving it visible would be a
    /// false affordance, so the Bar steps out of the way for as long as the
    /// overview is up.
    fn set_overview_hidden(&mut self, hidden: bool);

    /// Breathe the button under the pointer and settle the rest.
    fn set_button_highlight(&mut self, display_id: u32, action: Option<Action>);

    /// Show or move the floating drag preview.
    fn show_drag_preview(&mut self, display_id: u32, preview: &DragPreview);

    /// Take the floating drag preview away.
    fn hide_drag_preview(&mut self, display_id: u32);
}

#[derive(Debug)]
#[allow(clippy::struct_excessive_bools)] // Independent capability/style flags.
pub(crate) struct ViewState {
    display: BarDisplay,
    layout: BarLayout,
    motion: BarMotion,
    surface: BarSurfaceGeometry,
    metrics: BarMetrics,
    /// The panel window's frame, used to turn the adapter's global pointer into
    /// the viewport coordinates the hit tests and hover use.
    panel_frame: Rect,
    /// The display's frame, which the drag preview clamps itself to.
    screen_frame: Rect,
    /// The last global pointer the adapter read, kept so a publish can place the
    /// drag preview without asking the surface again.
    pointer: Option<(f64, f64)>,
    space_scroll: HashMap<u64, f64>,
    can_focus_spaces: bool,
    can_move_windows: bool,
    pressed: Option<BarDrag>,
    release_observed_at: Option<Instant>,
    floating_order: HashMap<u64, Vec<i32>>,
    preferences: BarPreferences,
    /// Runtime-only collapse state: with autohide on, every Bar starts
    /// collapsed (the sliver is the resting state); otherwise expanded.
    /// Nothing persists this.
    collapsed: bool,
    /// When the pill puts itself away if the pointer stays off it. Armed on
    /// every expansion, suspended while the pointer is on the pill, re-armed
    /// on leaving, spent by collapsing. The hotkey hides at once instead.
    hide_at: Option<Instant>,
    /// This display's settle gate for attention transitions: newcomers hold
    /// past menu-click flicker, round trips clear silently, and a settled
    /// newcomer expands the pill through `poll_attention`.
    attention_gate: SettleGate<Attention>,
    /// Whether the pointer is on the Bar at all: the pill while expanded, the
    /// sliver's hit zone while collapsed. This is what makes the panel
    /// interactive, so the menu bar underneath keeps everything the Bar is not
    /// drawing.
    hovered: bool,
    /// Which toolbar button the pointer is over, if any.
    hover_button: Option<Action>,
    /// Which strip item the pointer is over: a window icon or a Space lane.
    /// Icons get a wash, both get a tooltip; lanes never shrink.
    hover_item: Option<HoverItem>,
    /// When the current hover item took over. A tooltip appears only once the
    /// same item has held this long, so passing over stays silent.
    hover_since: Option<Instant>,
    /// The tooltip the view should draw right now, decided by `poll_tooltip`.
    tooltip: Option<TooltipPayload>,
    /// The window icon under a held press, drawn shrunk until the release,
    /// the drag, or the cancellation takes it away.
    press_item: Option<HoverItem>,
    /// Whether a system overview is showing. The overview takes the band for
    /// its own Spaces strip, so this Bar hides rather than drawing on it.
    overview_active: bool,
    /// Set when the panel's own rect must be recomputed: collapse and hover
    /// change the panel, not just its content.
    chrome_dirty: bool,
    /// Eased motion of the Bar between expanded and collapsed.
    chrome: EasedProgress,
}

impl ViewState {
    pub(crate) fn new(display: BarDisplay, prepared: &Prepared) -> Self {
        let layout = BarLayout::resolve_surface(
            &display,
            prepared.surface,
            &mut HashMap::new(),
            prepared.metrics,
        );
        let now = Instant::now();
        Self {
            display,
            motion: BarMotion::new(&layout, now),
            layout,
            surface: prepared.surface,
            metrics: prepared.metrics,
            panel_frame: prepared.panel_frame,
            screen_frame: prepared.screen_frame,
            pointer: None,
            space_scroll: HashMap::new(),
            can_focus_spaces: false,
            can_move_windows: false,
            pressed: None,
            release_observed_at: None,
            floating_order: HashMap::new(),
            preferences: prepared.preferences.clone(),
            collapsed: prepared.preferences.auto_hide,
            hide_at: None,
            attention_gate: SettleGate::new(ATTENTION_SETTLE),
            hovered: false,
            hover_item: None,
            hover_since: None,
            tooltip: None,
            press_item: None,
            hover_button: None,
            overview_active: false,
            chrome_dirty: false,
            chrome: EasedProgress::new(!prepared.preferences.auto_hide, now),
        }
    }

    pub(crate) fn reconcile(
        &mut self,
        display: BarDisplay,
        prepared: &Prepared,
        capabilities: BarCapabilities,
    ) {
        // Attention arrives as events now (`drain_attention_inbox` feeds the
        // settle gate); reconcile only refreshes geometry and capabilities.
        // Detection used to live here as a snapshot diff — see ADR 0019.
        self.display = display;
        self.can_focus_spaces = capabilities.focus_spaces;
        self.can_move_windows = capabilities.move_windows;
        self.overview_active = capabilities.overview_active;
        self.surface = prepared.surface;
        self.metrics = prepared.metrics;
        self.panel_frame = prepared.panel_frame;
        self.screen_frame = prepared.screen_frame;
        self.preferences.clone_from(&prepared.preferences);
        if self
            .pressed
            .as_ref()
            .is_some_and(|drag| !drag.is_valid(&self.display))
        {
            self.pressed = None;
        }
        if !self.can_move_windows
            && let Some(drag) = &mut self.pressed
        {
            drag.target = None;
        }
        let target_missing = self
            .pressed
            .as_ref()
            .is_some_and(|drag| !drag.target_valid(&self.display));
        if target_missing && let Some(drag) = &mut self.pressed {
            drag.target = None;
        }
        self.sync_floating_order();
        self.relayout();
    }

    pub(crate) fn is_animating(&self) -> bool {
        self.motion.is_active() || self.chrome.is_active() || self.drag_active()
    }

    pub(crate) fn drag_active(&self) -> bool {
        self.pressed.as_ref().is_some_and(|drag| drag.active)
    }

    pub(crate) fn display_active(&self) -> bool {
        self.display.active
    }

    /// Records the global pointer a later publish uses to place the drag
    /// preview, without recomputing hover.
    pub(crate) fn set_pointer(&mut self, pointer: (f64, f64)) {
        self.pointer = Some(pointer);
    }

    /// Converts the adapter's global pointer into viewport coordinates and
    /// recomputes hover from it.
    pub(crate) fn update_pointer(&mut self, pointer: (f64, f64), now: Instant) {
        self.pointer = Some(pointer);
        let frame = self.panel_frame;
        let local = (pointer.0 - frame.x, frame.y + frame.height - pointer.1);
        let was_hovered = self.hovered;
        self.update_hover(local, now);
        // Leaving the pill re-arms the one countdown — but only on the true
        // edge, so hovering past without stopping does not keep postponing it.
        // collapse itself stays in `poll_hide`, which also demands the pointer
        // off the strip and the deadline past.
        if !self.collapsed && self.preferences.auto_hide && was_hovered && !self.hovered {
            self.hide_at = Some(now + HIDE_DELAY);
        }
    }

    /// Fires a settled attention transition: the gate holds newcomers past
    /// menu-click flicker and round trips clear silently, so only a real
    /// switch still standing at the deadline expands the pill — which then
    /// shares the one hide countdown. Respects the reveal switch and autohide
    /// here too, so flipping either mid-pending cannot sneak an expansion in.
    pub(crate) fn poll_attention(&mut self, now: Instant) {
        if self.overview_active
            || !self.preferences.reveal_on_focus_change
            || !self.preferences.auto_hide
        {
            return;
        }
        if self.attention_gate.poll(now).is_some() {
            self.set_collapsed(false, now);
        }
    }

    /// Spends the hide countdown: expanded, autohide on, pointer off the pill
    /// and off the strip, deadline past. Parking on the top edge still counts
    /// as engaged with the bar.
    pub(crate) fn poll_hide(&mut self, now: Instant) {
        let Some(deadline) = self.hide_at else {
            return;
        };
        if self.collapsed || !self.preferences.auto_hide || self.hovered {
            return;
        }
        if now < deadline {
            return;
        }
        if let Some(pointer) = self.pointer {
            let frame = self.panel_frame;
            if self.in_strip((pointer.0 - frame.x, frame.y + frame.height - pointer.1)) {
                return;
            }
        }
        self.set_collapsed(true, now);
    }

    pub(crate) fn drag_release_expired(&mut self, mouse_down: bool, now: Instant) -> bool {
        if mouse_down || !self.pressed.as_ref().is_some_and(|drag| drag.active) {
            self.release_observed_at = None;
            return false;
        }
        // Global button state can lead the queued mouseUp. This is only a
        // missing-event watchdog; normal releases must finish via mouseUp.
        let released = self.release_observed_at.get_or_insert(now);
        now.saturating_duration_since(*released) >= DRAG_RELEASE_GRACE
    }

    /// The whole pill, in viewport coordinates.
    pub(crate) fn panel_rect(&self) -> Rect {
        Rect {
            x: 0.0,
            y: 0.0,
            width: self.surface.width,
            height: self.layout.height,
        }
    }

    /// The pill at the current progress: what is left of the Bar's own rect on
    /// screen. It slides up out of the panel as the Bar collapses, leaving only
    /// the sliver the collapse path keeps drawing.
    fn band_rect(&self) -> Rect {
        super::placement::band_rect(
            (self.surface.width, self.layout.height),
            self.chrome.progress(),
        )
    }

    /// The collapsed Bar's visible remainder, in viewport coordinates. It does
    /// not move with the collapse: the pill slides out from behind it.
    fn sliver_rect(&self) -> Rect {
        super::placement::sliver_rect(self.surface.width)
    }

    /// Whether a viewport point is on the invisible catch strip: the
    /// display's full top edge, sliver-tall. Panel-local coordinates carry
    /// negative x outside the pill, which is exactly the slam zone.
    fn in_strip(&self, point: (f64, f64)) -> bool {
        super::placement::strip_hit_rect(self.panel_frame, self.screen_frame)
            .contains(point.0, point.1)
    }

    fn set_collapsed(&mut self, collapsed: bool, now: Instant) {
        if self.collapsed == collapsed {
            return;
        }
        self.collapsed = collapsed;
        // The one countdown: arming on every expansion covers strip, sliver,
        // hotkey, and reveal alike; collapsing spends it.
        self.hide_at = if collapsed {
            None
        } else {
            Some(now + HIDE_DELAY)
        };
        self.chrome.set_target(!collapsed, now);
        self.chrome_dirty = true;
    }

    fn take_chrome_dirty(&mut self) -> bool {
        std::mem::take(&mut self.chrome_dirty)
    }

    pub(crate) fn press_at(&mut self, point: (f64, f64)) -> Option<Action> {
        self.pressed = None;
        self.release_observed_at = None;
        // Any press is interaction: a pending reveal stands down.
        self.attention_gate.cancel();
        self.press_item = None;
        if self.collapsed {
            // The pill is gone; the top-edge strip is the only live chrome.
            // Touching it brings the pill back, and everything else here
            // belongs to the menu bar underneath.
            if self.in_strip(point) {
                self.set_collapsed(false, Instant::now());
            }
            return None;
        }
        let hit_layout = self.motion.presented.interaction_layout(&self.layout);
        if let Some(item) = window_at(&hit_layout, point)
            && let ItemKind::Window {
                key,
                space_id,
                operable,
                ..
            } = item.kind
            && self.space_shows_windows(space_id)
        {
            // The icon answers the press by shrinking until the release, the
            // drag, or the cancellation takes it away.
            self.press_item = Some(HoverItem::Window(key));
            // A retained icon whose native binding is unresolved is painted but
            // not a target: there is no id to command, and the last one it had
            // belongs to a surface that is gone.
            if !operable {
                return None;
            }
            // A drag can start in any Space that draws its windows; what a
            // release means is settled in `release_drag`, once it is known
            // whether the pointer moved.
            self.pressed = BarDrag::begin(&item, &self.motion.presented, point);
            return None;
        }
        space_at(&hit_layout, point)
            .filter(|_| self.can_focus_spaces)
            .map(|space_id| Action::FocusSpace { space_id })
    }

    fn relayout(&mut self) {
        let preview = self
            .pressed
            .as_ref()
            .map(|drag| drag.preview_display(&self.display));
        self.layout = BarLayout::resolve_surface(
            preview.as_ref().unwrap_or(&self.display),
            self.surface,
            &mut self.space_scroll,
            self.metrics,
        );
        self.motion.retarget(&self.layout, Instant::now());
    }

    pub(crate) fn drag_to(&mut self, point: (f64, f64), inside_view: bool) {
        self.release_observed_at = None;
        let hit_layout = self.motion.presented.interaction_layout(&self.layout);
        if let Some(drag) = &mut self.pressed {
            drag.move_pointer(point);
            drag.update_target(
                &self.display,
                &hit_layout,
                &self.motion.presented,
                self.can_move_windows && inside_view,
            );
        }
        self.relayout();
    }

    pub(crate) fn release_drag(&mut self, point: (f64, f64), inside_view: bool) -> Option<Action> {
        self.drag_to(point, inside_view);
        self.press_item = None;
        let pressed = self.pressed.take()?;
        let allowed = pressed.is_valid(&self.display)
            && (!pressed.active || self.can_move_windows && pressed.target_valid(&self.display));
        let action = if allowed {
            if pressed.active
                && let Some(DropTarget::Floating { anchor, before, .. }) = pressed.target
            {
                self.reorder_floating(pressed.space_id, pressed.window_id, anchor, before);
            }
            pressed.action(self.space_is_visible(pressed.space_id))
        } else {
            None
        };
        self.relayout();
        action
    }

    pub(crate) fn scroll(&mut self, point: (f64, f64), delta: f64) -> bool {
        let hit_layout = self.motion.presented.interaction_layout(&self.layout);
        let Some(space_id) = space_at(&hit_layout, point) else {
            return false;
        };
        let max_scroll = self.layout.max_space_scroll(space_id);
        if max_scroll <= 0.0 {
            return false;
        }
        let offset = self.space_scroll.entry(space_id).or_insert(0.0);
        *offset = (*offset + delta).clamp(0.0, max_scroll);
        self.relayout();
        true
    }

    pub(crate) fn cancel_drag(&mut self) {
        self.pressed = None;
        self.press_item = None;
        self.relayout();
    }

    pub(crate) fn toggle_collapse(&mut self, now: Instant) {
        // Manual either way: the hotkey owns the pill now, not any pending
        // reveal. Expanding still arms the countdown; hiding spends it.
        self.attention_gate.cancel();
        self.set_collapsed(!self.collapsed, now);
    }

    /// Recomputes hover from a pointer already in viewport coordinates.
    ///
    /// Touching the sliver brings the pill back at once, so the Bar needs no
    /// reveal click; leaving the pill is observed by [`Self::update_pointer`],
    /// which is the only place that may put it away.
    pub(crate) fn update_hover(&mut self, point: (f64, f64), now: Instant) {
        if self.collapsed {
            let hovered = self.in_strip(point);
            if hovered {
                // Anywhere along the top edge summons the pill, arming the one
                // countdown; parking on the edge holds it in `poll_hide`.
                self.attention_gate.cancel();
                self.set_collapsed(false, now);
            }
            if hovered != self.hovered {
                self.hovered = hovered;
                self.chrome_dirty = true;
            }
            self.hover_item = None;
            self.hover_since = None;
            self.tooltip = None;
            self.press_item = None;
            return;
        }
        let band = self.panel_rect();
        let hovered = band.contains(point.0, point.1);
        if hovered {
            // On the pill the pointer owns it: suspend the countdown, which
            // leaving re-arms.
            self.hide_at = None;
        }
        let hit_layout = self.motion.presented.interaction_layout(&self.layout);
        let hover_item = if hovered {
            hover_item_at(&hit_layout, point)
        } else {
            None
        };
        // Read before writing: the assignment below would make the later
        // comparison always equal and the hover would never mark itself dirty.
        let item_changed = hover_item != self.hover_item;
        if item_changed {
            self.hover_item = hover_item;
            self.hover_since = hover_item.map(|_| now);
        }
        let hover_button = if hovered {
            let controls = toolbar::configured_buttons(
                self.layout.height,
                self.preferences.show_mission_control,
                self.preferences.show_desktop,
            );
            let slide = self.band_rect().y;
            controls
                .iter()
                .find(|control| {
                    let rect = Rect {
                        x: control.rect.x + self.motion.presented.toolbar_origin,
                        y: control.rect.y + slide,
                        ..control.rect
                    };
                    point.0 >= rect.x
                        && point.0 <= rect.x + rect.width
                        && point.1 >= rect.y
                        && point.1 <= rect.y + rect.height
                })
                .map(|control| control.action.clone())
        } else {
            None
        };
        if hovered != self.hovered || hover_button != self.hover_button || item_changed {
            self.hovered = hovered;
            self.hover_button = hover_button;
            self.chrome_dirty = true;
        }
    }

    /// The configured hover hold before a tooltip appears: long enough to skip
    /// over on the way past, short enough to feel alive. Zero means the tooltip
    /// shows on the first frame the pointer rests on its target.
    fn tooltip_delay(&self) -> std::time::Duration {
        std::time::Duration::from_millis(self.preferences.tooltip_delay_ms)
    }

    /// Decides the tooltip for this frame: held hover past the delay, and
    /// nothing else going on. Returns whether the frame's tooltip changed.
    pub(crate) fn poll_tooltip(&mut self, now: Instant) -> bool {
        let delay = self.tooltip_delay();
        let held = self
            .hover_since
            .is_some_and(|since| now.saturating_duration_since(since) >= delay);
        let want = if self.collapsed
            || self.overview_active
            || !self.hovered
            || self.drag_active()
            || !held
        {
            None
        } else {
            self.hover_item.and_then(|item| self.tooltip_for(item))
        };
        if want == self.tooltip {
            false
        } else {
            self.tooltip = want;
            true
        }
    }

    /// The tooltip naming one hovered item: its text and the viewport rect it
    /// hangs under. Resolved from the presented layout, so it tracks the icons
    /// mid-animation rather than their resting slots.
    fn tooltip_for(&self, item: HoverItem) -> Option<TooltipPayload> {
        match item {
            HoverItem::Window(key) => {
                self.motion
                    .presented
                    .items
                    .iter()
                    .find_map(|visual| match &visual.item.kind {
                        ItemKind::Window {
                            key: candidate,
                            app_name,
                            title,
                            ..
                        } if *candidate == key => Some(TooltipPayload {
                            text: format!("{app_name} \u{2014} {title}"),
                            anchor: visual.item.rect,
                        }),
                        _ => None,
                    })
            }
            HoverItem::Space(space_id) => {
                self.motion
                    .presented
                    .items
                    .iter()
                    .find_map(|visual| match &visual.item.kind {
                        ItemKind::Space {
                            space_id: candidate,
                            ordinal,
                            ..
                        } if *candidate == space_id => Some(TooltipPayload {
                            text: format!("Space {} \u{2014} click to switch", ordinal + 1),
                            anchor: visual.item.space_background_rect(),
                        }),
                        _ => None,
                    })
            }
        }
    }

    /// The wash behind one hovered icon, in the presented layout's coordinates.
    /// Space lanes get no wash — the prototype settled that — only a tooltip.
    fn wash_rect(&self, item: HoverItem) -> Option<Rect> {
        let HoverItem::Window(key) = item else {
            return None;
        };
        self.motion.presented.items.iter().find_map(|visual| {
            matches!(&visual.item.kind, ItemKind::Window { key: candidate, .. } if *candidate == key)
                .then(|| visual.item.rect.inset(-2.0))
        })
    }

    /// The icon rect a held press shrinks, in the presented layout's
    /// coordinates. Lanes never shrink: their switch is the feedback.
    fn shrink_rect(&self) -> Option<Rect> {
        let HoverItem::Window(key) = self.press_item? else {
            return None;
        };
        if self.drag_active() {
            return None;
        }
        self.motion.presented.items.iter().find_map(|visual| {
            matches!(&visual.item.kind, ItemKind::Window { key: candidate, .. } if *candidate == key)
                .then_some(visual.item.rect)
        })
    }

    /// Advances the pause-free parts: motion, the dirty panel, and every eased
    /// transition. Returns whether anything on screen changed.
    pub(crate) fn advance(&mut self, now: Instant) -> bool {
        let mut changed = self.motion.advance(now);
        changed |= self.take_chrome_dirty();
        changed |= self.chrome.advance(now);
        changed
    }

    pub(crate) fn render_frame(&self) -> RenderFrame {
        let wash = self.hover_item.and_then(|item| self.wash_rect(item));
        RenderFrame {
            presentation: self.motion.presented.clone(),
            preferences: self.preferences.clone(),
            band: self.band_rect(),
            handle: self.sliver_rect(),
            chrome_progress: self.chrome.progress(),
            drag: self
                .pressed
                .clone()
                .filter(|drag| drag.active && self.can_move_windows),
            hover_wash: wash,
            press_shrink: self.shrink_rect(),
            tooltip: self.tooltip.clone(),
        }
    }

    /// Sends every non-drawing effect for this display.
    pub(crate) fn publish(&self, display_id: u32, surface: &mut dyn BarSurface) {
        let buttons = toolbar::configured_buttons(
            self.layout.height,
            self.preferences.show_mission_control,
            self.preferences.show_desktop,
        );
        surface.sync_toolbar(
            display_id,
            &self.preferences,
            self.motion.presented.toolbar_origin,
            self.band_rect().y,
            &buttons,
            self.chrome.progress() <= 0.01,
        );
        surface.set_button_highlight(display_id, self.hover_button.clone());
        surface.set_interactive(display_id, self.hovered);
        match self.drag_preview() {
            Some(preview) => surface.show_drag_preview(display_id, &preview),
            None => surface.hide_drag_preview(display_id),
        }
    }

    fn drag_preview(&self) -> Option<DragPreview> {
        let drag = self
            .pressed
            .as_ref()
            .filter(|drag| drag.active && self.can_move_windows)?;
        let pointer = self.pointer?;
        let (rect, items) = drag.ghost_geometry(pointer, self.screen_frame);
        Some(DragPreview { rect, items })
    }

    fn sync_floating_order(&mut self) {
        for space in &mut self.display.spaces {
            let observed = space
                .floating
                .iter()
                .map(|window| window.id)
                .collect::<Vec<_>>();
            let order = self.floating_order.entry(space.id).or_default();
            order.retain(|window_id| observed.contains(window_id));
            for window_id in observed {
                if !order.contains(&window_id) {
                    order.push(window_id);
                }
            }
            space.floating.sort_by_key(|window| {
                order
                    .iter()
                    .position(|window_id| *window_id == window.id)
                    .unwrap_or(usize::MAX)
            });
        }
    }

    fn reorder_floating(&mut self, space_id: u64, window_id: i32, anchor: i32, before: bool) {
        let Some(order) = self.floating_order.get_mut(&space_id) else {
            return;
        };
        let Some(source) = order.iter().position(|candidate| *candidate == window_id) else {
            return;
        };
        order.remove(source);
        let Some(anchor) = order.iter().position(|candidate| *candidate == anchor) else {
            return;
        };
        order.insert(if before { anchor } else { anchor + 1 }, window_id);
        self.sync_floating_order();
        self.relayout();
    }

    fn space_is_visible(&self, space_id: u64) -> bool {
        self.display
            .spaces
            .iter()
            .any(|space| space.id == space_id && space.visible)
    }

    /// Whether a Space draws its windows, and so whether they are worth aiming
    /// at. A collapsed Space draws a deck instead: clicking it means "take me
    /// there", not "this icon".
    fn space_shows_windows(&self, space_id: u64) -> bool {
        !self.preferences.collapse_inactive_spaces || self.space_is_visible(space_id)
    }
}

/// Everything derived once per display update that both a fresh and an existing
/// [`ViewState`] need: the resolved placement and the measured metrics.
pub(crate) struct Prepared {
    surface: BarSurfaceGeometry,
    metrics: BarMetrics,
    preferences: BarPreferences,
    panel_frame: Rect,
    screen_frame: Rect,
}

impl Prepared {
    fn from(geometry: BarScreenGeometry, base: &BarPreferences, display: &BarDisplay) -> Self {
        let band = placement::band_height(
            display.band.map(f64::from),
            geometry.frame,
            geometry.visible_frame,
            geometry.safe_area_top,
            geometry.menu_bar_thickness,
        );
        // The one place the drawing envelope is applied: the layout band is
        // exact, the drawn band is clamped, and everything below derives from
        // the clamped value.
        let preferences = base.for_menu_height(band);
        let metrics = super::layout::display_metrics(display, &preferences, geometry.label_width);
        // The pill wraps its content: the unsqueezed group, plus the keep-out
        // gap when the hardware has a notch. The notch sits at the screen's
        // top centre and the pill centres on the screen, so a centred pill
        // always straddles it — there is no miss case to fall back from.
        let margin = metrics.horizontal_padding;
        let hardware_gap = placement::notch_gap(
            geometry.notch_left,
            geometry.notch_right,
            preferences.height,
        );
        let gap_width = hardware_gap.map_or(0.0, |gap| gap.width + margin * 2.0);
        let (content, left) =
            BarLayout::pill_content(display, &metrics, preferences.notch_side, gap_width);
        let mut pill = placement::panel_rect(geometry.frame, content, preferences.height);
        if hardware_gap.is_some() && pill.width < geometry.frame.width {
            // Balance the lanes: sit where the left lane fits exactly, so
            // neither lane squeezes. A pill clamped to the screen stays
            // centred and scrolls instead.
            if let Some(gap) = hardware_gap {
                let balanced = gap.x - margin - left - placement::PILL_SIDE_PADDING;
                pill.x = balanced.clamp(
                    geometry.frame.x,
                    (geometry.frame.x + geometry.frame.width - pill.width).max(geometry.frame.x),
                );
            }
        }
        // A pill that somehow misses the notch gets a single lane: the gap is
        // only real where it overlaps the pill.
        let overlap =
            hardware_gap.filter(|gap| gap.x < pill.x + pill.width && gap.x + gap.width > pill.x);
        let surface = placement::surface(pill, overlap, preferences.notch_side);
        Self {
            surface,
            metrics,
            preferences,
            panel_frame: pill,
            screen_frame: geometry.frame,
        }
    }
}

/// The Bar's decision core: every display's interaction state plus the update,
/// animate and collapse coordination. It holds no native handles.
#[derive(Debug, Default)]
pub(crate) struct Bar {
    preferences: BarPreferences,
    displays: HashMap<u32, ViewState>,
    /// The last split signature warned per display: `display.id` → the
    /// `(band, drawn.to_bits())` pair already logged. Kept across rounds so a
    /// permanent split is recomputed every second but logged once.
    band_split: HashMap<u32, (i32, u64)>,
}

impl Bar {
    /// Feeds drained attention transitions into each display's settle gate.
    /// Unknown displays (vanished between emission and drain) are ignored.
    /// Feeding is unconditional — firing stays gated on the reveal switch and
    /// autohide in `poll_attention`, so flipping either mid-pending cannot
    /// sneak an expansion in.
    pub(crate) fn ingest_attention(&mut self, transitions: Vec<AttentionTransition>, now: Instant) {
        for transition in transitions {
            if let Some(state) = self.displays.get_mut(&transition.display) {
                state.attention_gate.push(transition.new, now);
            }
        }
    }

    pub(crate) fn update(
        &mut self,
        snapshot: BarSnapshot,
        preferences: BarPreferences,
        surface: &mut dyn BarSurface,
    ) -> BarOutcome {
        self.preferences = preferences;
        let capabilities = BarCapabilities {
            focus_spaces: snapshot.can_focus_spaces,
            move_windows: snapshot.can_move_windows,
            overview_active: snapshot.overview_active,
        };
        let mut retained = HashSet::new();
        for display in &snapshot.displays {
            let Some(geometry) = surface.screen_geometry(display, &self.preferences) else {
                continue;
            };
            retained.insert(display.id);
            let prepared = Prepared::from(geometry, &self.preferences, display);
            // A split is a persistent property of one screen, so it is logged
            // once per signature, not once per second: the same `(display_id,
            // band, drawn)` recomputes every round but only the first is sent.
            let display_id = display.id;
            match display.band {
                Some(band) => {
                    let drawn = prepared.preferences.height;
                    if (drawn - f64::from(band)).abs() > f64::EPSILON {
                        let signature = (band, drawn.to_bits());
                        if self.band_split.get(&display_id) != Some(&signature) {
                            warn!(
                                display_id,
                                band, drawn, "menu-bar band split: layout top vs drawn band"
                            );
                            self.band_split.insert(display_id, signature);
                        }
                    } else {
                        self.band_split.remove(&display_id);
                    }
                }
                None => {
                    self.band_split.remove(&display_id);
                }
            }
            let state = self
                .displays
                .entry(display.id)
                .or_insert_with(|| ViewState::new(display.clone(), &prepared));
            state.reconcile(display.clone(), &prepared, capabilities);
            surface.ensure_panel(display.id, &prepared.preferences, prepared.panel_frame);
            state.publish(display.id, surface);
            surface.present(display.id, &state.render_frame());
        }

        // Written every frame, including the `false` that brings the Bar back
        // the moment the overview closes.
        surface.set_overview_hidden(self.overview_is_active());

        let gone = self
            .displays
            .keys()
            .copied()
            .filter(|id| !retained.contains(id))
            .collect::<Vec<_>>();
        for display_id in gone {
            self.displays.remove(&display_id);
            self.band_split.remove(&display_id);
            surface.remove_panel(display_id);
        }
        BarOutcome::default()
    }

    /// Whether any Bar this process draws should be hidden right now.
    ///
    /// The overview is a property of the desktop, not of one display, so any
    /// display seeing it hides: Mission Control's strip spans the band macOS
    /// gives the Bar, whichever screen the pointer is on.
    fn overview_is_active(&self) -> bool {
        self.displays.values().any(|state| state.overview_active)
    }

    /// Applies queued interactions, advances every animation, and presents only
    /// the frames that changed.
    pub(crate) fn animate(&mut self, now: Instant, surface: &mut dyn BarSurface) -> BarOutcome {
        let poll = surface.poll();
        let mut outcome = BarOutcome::default();
        for input in poll.inputs {
            outcome
                .actions
                .extend(self.handle(input, poll.pointer, surface));
        }
        let ids = self.displays.keys().copied().collect::<Vec<_>>();
        for display_id in ids {
            let Some(state) = self.displays.get_mut(&display_id) else {
                continue;
            };
            state.update_pointer(poll.pointer, now);
            state.poll_attention(now);
            state.poll_hide(now);
            let tooltip_changed = state.poll_tooltip(now);
            if state.drag_active() && state.drag_release_expired(poll.mouse_button_down, now) {
                state.cancel_drag();
            }
            let changed = state.advance(now) || tooltip_changed;
            state.publish(display_id, surface);
            if changed {
                surface.present(display_id, &state.render_frame());
            }
        }
        surface.set_overview_hidden(self.overview_is_active());
        outcome
    }

    /// Collapses or expands the Bar on the display the user is working on.
    pub(crate) fn toggle_collapse(
        &mut self,
        now: Instant,
        surface: &mut dyn BarSurface,
    ) -> BarOutcome {
        let Some(display_id) = self.active_display() else {
            return BarOutcome::default();
        };
        let Some(state) = self.displays.get_mut(&display_id) else {
            return BarOutcome::default();
        };
        state.toggle_collapse(now);
        state.publish(display_id, surface);
        surface.present(display_id, &state.render_frame());
        BarOutcome::default()
    }

    pub(crate) fn is_animating(&self) -> bool {
        self.displays.values().any(ViewState::is_animating)
    }

    fn active_display(&self) -> Option<u32> {
        self.displays
            .iter()
            .find(|(_, state)| state.display_active())
            .map(|(display_id, _)| *display_id)
            .or_else(|| self.displays.keys().copied().min())
    }

    fn handle(
        &mut self,
        input: BarInput,
        pointer: (f64, f64),
        surface: &mut dyn BarSurface,
    ) -> Vec<Action> {
        let display_id = input.display_id();
        let Some(state) = self.displays.get_mut(&display_id) else {
            return Vec::new();
        };
        state.set_pointer(pointer);
        let mut actions = Vec::new();
        match input {
            BarInput::Press { point, .. } => {
                if let Some(action) = state.press_at(point) {
                    actions.push(action);
                }
            }
            BarInput::Drag { point, .. } => {
                let inside = state.panel_rect().contains(point.0, point.1);
                state.drag_to(point, inside);
            }
            BarInput::Release { point, .. } => {
                let inside = state.panel_rect().contains(point.0, point.1);
                if let Some(action) = state.release_drag(point, inside) {
                    actions.push(action);
                }
            }
            BarInput::Scroll { point, delta, .. } => {
                state.scroll(point, delta);
            }
            BarInput::Cancel { .. } => state.cancel_drag(),
            BarInput::Activate { action, .. } => {
                // The toolbar's own actions take the drag out from under them,
                // exactly as the view used to before dispatching.
                state.cancel_drag();
                actions.push(action);
            }
        }
        state.publish(display_id, surface);
        surface.present(display_id, &state.render_frame());
        actions
    }
}

#[cfg(test)]
mod tests {
    use super::super::layout::BarAlign;
    use super::super::preferences::NotchSide;
    use super::*;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;
    use tracing_subscriber::prelude::*;

    /// Captures the `message` field of every tracing event, so a test can count
    /// the warnings the Bar emits without a live subscriber.
    #[derive(Clone, Default)]
    struct Messages(Arc<Mutex<Vec<String>>>);

    impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for Messages {
        fn on_event(
            &self,
            event: &tracing::Event<'_>,
            _: tracing_subscriber::layer::Context<'_, S>,
        ) {
            struct Visitor(String);
            impl tracing::field::Visit for Visitor {
                fn record_debug(
                    &mut self,
                    field: &tracing::field::Field,
                    value: &dyn std::fmt::Debug,
                ) {
                    if field.name() == "message" {
                        self.0 = format!("{value:?}");
                    }
                }
            }
            let mut visitor = Visitor(String::new());
            event.record(&mut visitor);
            self.0.lock().unwrap().push(visitor.0);
        }
    }

    fn split_warns(logs: &Messages) -> usize {
        logs.0
            .lock()
            .unwrap()
            .iter()
            .filter(|message| message.contains("menu-bar band split"))
            .count()
    }

    fn band_display(band: Option<i32>) -> BarDisplay {
        BarDisplay {
            band,
            ..crate::bar::layout::tests::display()
        }
    }

    /// Screen 1's native observations: top inset 24, no notch, status bar 22.
    fn split_geometry() -> BarScreenGeometry {
        BarScreenGeometry {
            frame: Rect {
                x: 0.0,
                y: 0.0,
                width: 1200.0,
                height: 800.0,
            },
            visible_frame: Rect {
                x: 0.0,
                y: 0.0,
                width: 1200.0,
                height: 776.0,
            },
            safe_area_top: 0.0,
            menu_bar_thickness: 22.0,
            notch_left: Rect::default(),
            notch_right: Rect::default(),
            label_width: 0.0,
        }
    }

    /// Native observations that deliberately contradict the authoritative band:
    /// top inset 37, notch 37, status bar 22.
    fn contradictory_geometry() -> BarScreenGeometry {
        BarScreenGeometry {
            visible_frame: Rect {
                x: 0.0,
                y: 0.0,
                width: 1200.0,
                height: 763.0,
            },
            safe_area_top: 37.0,
            ..split_geometry()
        }
    }

    fn drag_state() -> (ViewState, (f64, f64)) {
        let display = crate::bar::layout::tests::display();
        // No AppKit font calls: this exercises the real event-state path offscreen.
        let preferences = BarPreferences {
            show_workspace_labels: false,
            auto_hide: false,
            ..BarPreferences::default()
        };
        let surface = BarSurfaceGeometry {
            width: 1200.0,
            notch: None,
            bias: NotchSide::Balanced,
        };
        let mut state = ViewState::new(
            display,
            &Prepared {
                surface,
                metrics: preferences.metrics(),
                preferences,
                panel_frame: Rect {
                    x: 0.0,
                    y: 100.0,
                    width: 1200.0,
                    height: 600.0,
                },
                screen_frame: Rect {
                    x: 0.0,
                    y: 0.0,
                    width: 1200.0,
                    height: 800.0,
                },
            },
        );
        state.can_focus_spaces = true;
        state.can_move_windows = true;
        let item = state
            .layout
            .items
            .iter()
            .find(|item| matches!(item.kind, ItemKind::Window { window_id: 1, .. }))
            .unwrap();
        let pressed = BarDrag::begin(
            item,
            &state.motion.presented,
            (item.rect.x + 2.0, item.rect.y + 2.0),
        );
        state.pressed = pressed;
        let target = state
            .layout
            .items
            .iter()
            .find(|item| {
                matches!(
                    item.kind,
                    ItemKind::ColumnDrop {
                        anchor_window_id: 3,
                        placement: spool_shared_types::commands::Placement::After,
                        ..
                    }
                )
            })
            .unwrap();
        let point = (target.rect.x + target.rect.width / 2.0, target.rect.y + 8.0);
        (state, point)
    }

    /// Re-derives the layout metrics after a test mutates a preference; the
    /// update path would have passed these in with the new preferences.
    fn reload_metrics(state: &mut ViewState) {
        state.metrics =
            super::super::layout::display_metrics(&state.display, &state.preferences, 0.0);
    }

    #[test]
    fn space_blank_padding_is_clickable_throughout_animation() {
        let display = crate::bar::layout::tests::display();
        let now = Instant::now();
        let initial = BarLayout::resolve(&display, 1200.0);
        let mut motion = BarMotion::new(&initial, now);
        let mut expanded = display.clone();
        expanded.spaces[2].visible = true;
        let target = BarLayout::resolve(&expanded, 1200.0);
        motion.retarget(&target, now);
        for millis in [0, 30, 120, 240] {
            motion.advance(now + std::time::Duration::from_millis(millis));
            let frame = &motion.presented;
            let hits = frame.interaction_layout(&target);
            for space in &display.spaces {
                let rect = frame.space_rect(space.id).unwrap();
                for y in [1.0, frame.height - 1.0] {
                    let point = (rect.x + rect.width / 2.0, y);
                    assert!(window_at(&hits, point).is_none());
                    assert_eq!(
                        space_at(&hits, point),
                        Some(space.id),
                        "Space {} blank padding at y={y} must be clickable",
                        space.id
                    );
                }
            }
        }
    }

    #[test]
    fn space_background_leaves_menu_bar_gaps_without_shrinking_click_regions() {
        let display = crate::bar::layout::tests::display();
        for height in [22.0, 24.0, 37.0] {
            let prefs = BarPreferences::default().for_menu_height(height);
            let layout = BarLayout::resolve_with_metrics(
                &display,
                1200.0,
                &mut HashMap::new(),
                prefs.metrics(),
                BarAlign::Center,
            );
            let motion = BarMotion::new(&layout, Instant::now());
            let hits = motion.presented.interaction_layout(&layout);
            for item in &layout.items {
                let ItemKind::Space { space_id, .. } = item.kind else {
                    continue;
                };
                let background = item.space_background_rect();
                assert!((background.y - 3.0).abs() < f64::EPSILON);
                assert!((height - background.y - background.height - 3.0).abs() < f64::EPSILON);
                for y in [1.0, height - 1.0] {
                    let point = (item.rect.x + item.rect.width / 2.0, y);
                    assert!(!background.contains(point.0, point.1));
                    assert_eq!(space_at(&hits, point), Some(space_id));
                }
            }
            assert!(
                BarPreferences::rgba(&prefs.background_color, [1.0; 4])[3].abs() < f64::EPSILON
            );
        }
    }

    #[test]
    fn blank_space_clicks_dispatch_focus_without_changing_window_clicks() {
        let (mut state, _) = drag_state();
        for space_id in [10, 11, 12] {
            let rect = state.motion.presented.space_rect(space_id).unwrap();
            for y in [1.0, state.layout.height - 1.0] {
                let point = (rect.x + rect.width / 2.0, y);
                assert_eq!(state.press_at(point), Some(Action::FocusSpace { space_id }));
                assert!(state.pressed.is_none());
                state.can_focus_spaces = false;
                assert!(state.press_at(point).is_none());
                state.can_focus_spaces = true;
            }
        }
        let icon = state
            .layout
            .items
            .iter()
            .find(|item| matches!(item.kind, ItemKind::Window { window_id: 1, .. }))
            .unwrap()
            .rect;
        let point = (icon.x + 2.0, icon.y + 2.0);
        assert!(state.press_at(point).is_none());
        assert_eq!(state.pressed.as_ref().unwrap().window_id, 1);
        assert_eq!(
            state.release_drag(point, true),
            Some(Action::FocusWindow { window_id: 1 })
        );
    }

    #[test]
    fn mouse_drag_path_animates_preview_and_only_returns_command_on_release() {
        let (mut state, point) = drag_state();
        let original = state.display.clone();
        let original_layout = state.layout.clone();
        state.drag_to(point, true);
        assert_ne!(state.layout, original_layout);
        assert!(state.motion.is_active());
        assert_eq!(state.display, original);
        state
            .motion
            .advance(Instant::now() + std::time::Duration::from_secs(1));
        assert!(
            state
                .pressed
                .as_ref()
                .unwrap()
                .gap_rect(&state.motion.presented)
                .is_some()
        );
        assert!(matches!(
            state.release_drag(point, true),
            Some(Action::ReorderColumn {
                window_id: 1,
                anchor_window_id: 3,
                ..
            })
        ));
        assert!(state.pressed.is_none());
        assert_eq!(state.display, original);
        assert_eq!(state.layout, original_layout);
    }

    #[test]
    fn drag_survives_button_release_before_the_native_mouse_up_arrives() {
        for cross_space in [false, true] {
            let (mut state, reorder_point) = drag_state();
            let source = state
                .layout
                .items
                .iter()
                .find(|item| matches!(item.kind, ItemKind::Window { window_id: 1, .. }))
                .unwrap()
                .rect;
            state.press_at((source.x + 2.0, source.y + 2.0));
            let point = if cross_space {
                let target = state.motion.presented.space_rect(10).unwrap();
                (target.x + target.width / 2.0, target.y + 2.0)
            } else {
                reorder_point
            };
            state.drag_to(point, true);
            assert!(state.pressed.as_ref().unwrap().target.is_some());
            let now = Instant::now();
            for millis in [0, 16, 100, 249] {
                assert!(
                    !state.drag_release_expired(false, now + Duration::from_millis(millis)),
                    "global button state must not cancel a native mouseUp that has not arrived yet"
                );
            }
            let expected = if cross_space {
                Action::MoveColumnToSpace {
                    window_id: 1,
                    space_id: 10,
                    move_focus: spool_shared_types::commands::MoveFocus::Follow,
                }
            } else {
                Action::ReorderColumn {
                    window_id: 1,
                    anchor_window_id: 3,
                    placement: spool_shared_types::commands::Placement::After,
                }
            };
            assert_eq!(state.release_drag(point, true), Some(expected));
            assert!(
                state.release_drag(point, true).is_none(),
                "release dispatches only once"
            );
        }
    }

    #[test]
    fn missing_mouse_up_expires_but_native_pointer_events_reset_the_watchdog() {
        let (mut state, point) = drag_state();
        state.drag_to(point, true);
        let now = Instant::now();
        assert!(!state.drag_release_expired(false, now));
        assert!(!state.drag_release_expired(false, now + Duration::from_millis(249)));
        assert!(state.drag_release_expired(false, now + DRAG_RELEASE_GRACE));

        assert!(!state.drag_release_expired(true, now + Duration::from_millis(300)));
        assert!(!state.drag_release_expired(false, now + Duration::from_millis(600)));
        state.drag_to(point, true);
        assert!(!state.drag_release_expired(false, now + Duration::from_millis(900)));

        let source = state
            .motion
            .presented
            .items
            .iter()
            .find(|item| matches!(item.item.kind, ItemKind::Window { window_id: 1, .. }))
            .unwrap()
            .item
            .rect;
        state.press_at((source.x + 2.0, source.y + 2.0));
        state.drag_to(point, true);
        assert!(!state.drag_release_expired(false, now + Duration::from_secs(2)));
    }

    #[test]
    fn toolbar_has_no_space_or_window_hit_targets_during_scroll_animation() {
        let display = crate::bar::layout::tests::display();
        let now = Instant::now();
        let initial = BarLayout::resolve(&display, 150.0);
        let target = BarLayout::resolve(&display, 150.0);
        let mut motion = BarMotion::new(&initial, now);
        motion.retarget(&target, now);
        for millis in [0, 30, 120, 240] {
            motion.advance(now + std::time::Duration::from_millis(millis));
            let frame = &motion.presented;
            let hits = frame.interaction_layout(&target);
            for button in toolbar::buttons(frame.height) {
                let point = (
                    button.rect.x + button.rect.width / 2.0,
                    button.rect.y + button.rect.height / 2.0,
                );
                assert!(window_at(&hits, point).is_none());
                assert!(space_at(&hits, point).is_none());
            }
            for hit in hits.items.iter().filter(|item| item.rect.width > 0.0) {
                assert!(hit.rect.x >= frame.content_left);
            }
        }
    }

    #[test]
    fn notch_clips_each_space_and_has_no_hits_during_scroll_or_rebalance() {
        let mut display = crate::bar::layout::tests::display();
        let surface = BarSurfaceGeometry {
            width: 520.0,
            notch: Some(Rect {
                x: 180.0,
                y: 0.0,
                width: 140.0,
                height: 34.0,
            }),
            bias: NotchSide::Balanced,
        };
        let now = Instant::now();
        let initial = BarLayout::resolve_surface(
            &display,
            surface,
            &mut HashMap::new(),
            BarMetrics::default(),
        );
        let mut motion = BarMotion::new(&initial, now);
        // A Space on each side of the notch scrolls inside its own slot; the
        // notch itself stays dead either way.
        let left = initial
            .spans
            .iter()
            .find(|span| span.rect.x < 180.0)
            .map(|span| span.space_id);
        let right = initial
            .spans
            .iter()
            .rev()
            .find(|span| span.rect.x > 320.0)
            .map(|span| span.space_id);
        for scrolled in [left, right, None] {
            let mut scroll = HashMap::new();
            if let Some(space_id) = scrolled {
                scroll.insert(space_id, f64::MAX);
            }
            let target =
                BarLayout::resolve_surface(&display, surface, &mut scroll, BarMetrics::default());
            motion.retarget(&target, now);
            for millis in [0, 30, 120, 240] {
                motion.advance(now + std::time::Duration::from_millis(millis));
                let frame = &motion.presented;
                let hits = frame.interaction_layout(&target);
                for x in [181.0, 250.0, 319.0] {
                    assert!(!frame.over_space_strip((x, 17.0)));
                    assert!(window_at(&hits, (x, 17.0)).is_none());
                    assert!(space_at(&hits, (x, 17.0)).is_none());
                }
                for visual in &frame.items {
                    let viewport = frame.viewport(visual.space_id());
                    let lane = frame.split.as_ref().unwrap().viewport(
                        visual.space_id(),
                        frame.width,
                        frame.height,
                        frame.content_left,
                    );
                    if viewport.width > 0.0 {
                        assert_eq!(viewport, viewport.intersection(lane));
                    }
                }
            }
        }
        display.spaces.remove(0);
        let target = BarLayout::resolve_surface(
            &display,
            surface,
            &mut HashMap::new(),
            BarMetrics::default(),
        );
        motion.retarget(&target, now);
        assert!(
            !motion.is_active(),
            "membership changes must not animate across the notch"
        );
        assert_eq!(motion.presented.split, target.split);
    }

    #[test]
    fn releasing_over_notch_cancels_an_existing_drop_preview() {
        let (mut state, _) = drag_state();
        state.surface = BarSurfaceGeometry {
            width: 1000.0,
            notch: Some(Rect {
                x: 440.0,
                y: 0.0,
                width: 120.0,
                height: state.layout.height,
            }),
            bias: NotchSide::Balanced,
        };
        state.relayout();
        let target = state
            .layout
            .items
            .iter()
            .find(|item| {
                matches!(
                    item.kind,
                    ItemKind::ColumnDrop {
                        anchor_window_id: 3,
                        placement: spool_shared_types::commands::Placement::After,
                        ..
                    }
                )
            })
            .unwrap()
            .rect;
        // Activate the gesture before aiming at the drop slot: the slot can sit
        // inside the 4pt drag threshold of the grab point, and `active` is
        // sticky once set, so moving away first is enough.
        state.drag_to((900.0, target.y + 2.0), true);
        state.drag_to((target.x + target.width / 2.0, target.y + 2.0), true);
        assert!(state.pressed.as_ref().unwrap().target.is_some());
    }

    #[test]
    fn releasing_a_window_over_either_toolbar_button_cancels_the_drag() {
        for button in toolbar::buttons(34.0) {
            let (mut state, target) = drag_state();
            let original = state.display.clone();
            state.drag_to(target, true);
            assert!(state.pressed.as_ref().unwrap().target.is_some());
            let point = (
                button.rect.x + button.rect.width / 2.0,
                button.rect.y + button.rect.height / 2.0,
            );
            assert!(state.release_drag(point, true).is_none());
            assert!(state.pressed.is_none());
            assert_eq!(state.display, original);
        }
    }

    #[test]
    fn release_clears_preview_on_outside_drop_capability_loss_or_stale_source() {
        for scenario in 0..3 {
            let (mut state, point) = drag_state();
            state.drag_to(point, true);
            match scenario {
                1 => state.can_move_windows = false,
                2 => {
                    state.display.spaces[1].columns.remove(0);
                }
                _ => {}
            }
            assert!(state.release_drag(point, scenario != 0).is_none());
            assert!(state.pressed.is_none());
            let mut scroll = state.space_scroll.clone();
            assert_eq!(
                state.layout,
                BarLayout::resolve_with_metrics(
                    &state.display,
                    1200.0,
                    &mut scroll,
                    state.preferences.metrics(),
                    BarAlign::Center,
                )
            );
        }
    }

    #[test]
    fn scrolled_icons_are_not_hittable_outside_their_space() {
        let mut display = crate::bar::layout::tests::display();
        let template = display.spaces[1].floating[0].clone();
        for id in 20..40 {
            let mut window = template.clone();
            window.id = id;
            display.spaces[1].floating.push(window);
        }
        let mut scroll = HashMap::new();
        scroll.insert(11, 60.0);
        let layout = BarLayout::resolve_with_metrics(
            &display,
            700.0,
            &mut scroll,
            BarMetrics::default(),
            BarAlign::Center,
        );
        let slot = layout
            .spans
            .iter()
            .find(|span| span.space_id == 11)
            .expect("focused slot")
            .rect;
        let escaped = layout
            .items
            .iter()
            .find(|item| {
                matches!(item.kind, ItemKind::Window { space_id: 11, .. }) && item.rect.x < slot.x
            })
            .expect("an icon is scrolled out of its slot");
        let outside = (
            escaped.rect.x + 1.0,
            escaped.rect.y + escaped.rect.height / 2.0,
        );
        assert!(outside.0 < slot.x, "the probe point is left of the slot");
        let hit = window_at(&layout, outside);
        assert_ne!(
            hit.as_ref().map(|item| item.kind.space_id()),
            Some(11),
            "a clipped icon must not be hit through its raw rect"
        );

        let visible = layout
            .items
            .iter()
            .find(|item| {
                matches!(item.kind, ItemKind::Window { space_id: 11, .. })
                    && item.rect.x >= slot.x
                    && item.rect.x + item.rect.width <= slot.x + slot.width
            })
            .expect("an icon remains inside the slot");
        assert!(
            window_at(
                &layout,
                (
                    visible.rect.x + 1.0,
                    visible.rect.y + visible.rect.height / 2.0
                )
            )
            .is_some(),
            "icons inside the slot stay hittable"
        );
    }

    #[test]
    fn collapsing_slides_the_pill_out_and_leaves_the_sliver_behind() {
        use super::super::placement::SLIVER_HEIGHT;
        let (mut state, _) = drag_state();
        let pill = state.panel_rect();
        assert_eq!(state.band_rect(), pill, "expanded, the pill is the pill");
        // The sliver does not move with the collapse: the pill slides out
        // from behind it.
        let sliver = state.sliver_rect();
        assert!((sliver.width - pill.width).abs() < f64::EPSILON);
        assert!((sliver.height - SLIVER_HEIGHT).abs() < f64::EPSILON);
        assert!(sliver.y.abs() < f64::EPSILON, "glued to the screen top");

        state.set_collapsed(true, Instant::now());
        state
            .chrome
            .advance(Instant::now() + Duration::from_secs(1));
        let collapsed_pill = state.band_rect();
        assert!(
            (collapsed_pill.y + collapsed_pill.height).abs() < f64::EPSILON,
            "the pill has left through the screen's top edge"
        );
        assert_eq!(state.sliver_rect(), sliver, "the sliver stays where it was");
    }

    #[test]
    fn the_drawn_sliver_sits_inside_the_strip() {
        let (state, _) = drag_state();
        let sliver = state.sliver_rect();
        // Visible and hittable coincide vertically; the strip runs wider.
        assert!(state.in_strip((sliver.x + 1.0, sliver.y + 1.0)));
        assert!(state.in_strip((sliver.x + sliver.width - 1.0, sliver.y + 1.0)));
        assert!(!state.in_strip((sliver.x + 1.0, sliver.y + sliver.height + 0.5)));
    }

    #[test]
    fn the_sliver_expands_and_nothing_else_is_live_while_collapsed() {
        let (mut state, _) = drag_state();
        let pill = state.panel_rect();
        assert!(!state.collapsed, "this harness starts expanded");
        // The pill is not a collapse target: its clicks belong to Spaces and
        // windows, and nothing puts it away by mouse but leaving it.
        state.press_at((2.0, 2.0));
        assert!(!state.collapsed, "the pill does not collapse the Bar");

        state.set_collapsed(true, Instant::now());
        assert!(state.take_chrome_dirty(), "the panel must be rewritten");
        state
            .chrome
            .advance(Instant::now() + Duration::from_secs(1));
        // Collapsed, only the strip is live: the rest of the pill stays the
        // menu bar's. Below the strip but inside the pill, nothing answers.
        let below_sliver = super::super::placement::SLIVER_HEIGHT + 4.0;
        assert!(state.press_at((pill.width - 4.0, below_sliver)).is_none());
        assert!(state.collapsed, "the rest of the pill is the menu bar's");
        let sliver = state.sliver_rect();
        assert!(state.press_at((sliver.x + 2.0, sliver.y + 1.0)).is_none());
        assert!(!state.collapsed, "the sliver expands the Bar again");
    }

    /// A Bar with autohide and focus-reveal on, driven through reconcile like
    /// the update path does. Starts on the sliver with focus already sighted.
    /// A Bar with autohide and focus-reveal on, collapsed and idle. Attention
    /// arrives as events now, so the harness feeds the gate directly.
    fn revealing_state() -> ViewState {
        let display = crate::bar::layout::tests::display();
        let preferences = BarPreferences {
            show_workspace_labels: false,
            ..BarPreferences::default()
        };
        assert!(preferences.auto_hide);
        assert!(preferences.reveal_on_focus_change);
        let surface = BarSurfaceGeometry {
            width: 1200.0,
            notch: None,
            bias: NotchSide::Balanced,
        };
        let mut state = ViewState::new(
            display,
            &Prepared {
                surface,
                metrics: preferences.metrics(),
                preferences,
                panel_frame: Rect {
                    x: 0.0,
                    y: 100.0,
                    width: 1200.0,
                    height: 600.0,
                },
                screen_frame: Rect {
                    x: 0.0,
                    y: 0.0,
                    width: 1200.0,
                    height: 800.0,
                },
            },
        );
        state.can_focus_spaces = true;
        state.can_move_windows = true;
        assert!(state.collapsed, "autohide starts on the strip");
        state
    }

    fn attention(space: u64) -> Attention {
        Attention {
            space: Some(space),
            window: None,
        }
    }

    #[test]
    fn a_settled_switch_expands_past_the_delay() {
        use std::time::Duration;
        let mut state = revealing_state();
        let now = Instant::now();
        // The emitter seeds its baseline silently, so the first event the gate
        // ever sees is a real change.
        state.attention_gate.push(attention(10), now);
        state.poll_attention(now + Duration::from_millis(349));
        assert!(state.collapsed, "still settling");
        state.poll_attention(now + Duration::from_millis(350));
        assert!(!state.collapsed, "a settled switch reveals");
    }

    #[test]
    fn a_flap_back_cancels_without_expanding() {
        use std::time::Duration;
        let mut state = revealing_state();
        let now = Instant::now();
        // Settle a baseline first, the way one real switch would.
        state.attention_gate.push(attention(11), now);
        state.poll_attention(now + Duration::from_millis(400));
        assert!(!state.collapsed);
        state.set_collapsed(true, now + Duration::from_millis(400));
        state.hide_at = None;
        // A menu-click flap: away and back before the delay.
        state
            .attention_gate
            .push(attention(10), now + Duration::from_millis(500));
        state
            .attention_gate
            .push(attention(11), now + Duration::from_millis(600));
        state.poll_attention(now + Duration::from_secs(1));
        assert!(state.collapsed, "a round trip reveals nothing");
        // Settled back on the baseline: a later real change still fires.
        state
            .attention_gate
            .push(attention(12), now + Duration::from_millis(1100));
        state.poll_attention(now + Duration::from_millis(1450));
        assert!(!state.collapsed, "a settled switch reveals");
    }

    #[test]
    fn unchanged_feeds_silently() {
        use std::time::Duration;
        let mut state = revealing_state();
        let now = Instant::now();
        state.attention_gate.push(attention(11), now);
        state.poll_attention(now + Duration::from_millis(400));
        assert!(!state.collapsed, "the first real change reveals");
        state.set_collapsed(true, now + Duration::from_millis(400));
        state.hide_at = None;
        state
            .attention_gate
            .push(attention(11), now + Duration::from_millis(500));
        state.poll_attention(now + Duration::from_millis(900));
        assert!(state.collapsed, "feeding the same state reveals nothing");
    }

    #[test]
    fn no_reveal_when_the_option_is_off() {
        use std::time::Duration;
        let mut state = revealing_state();
        state.preferences.reveal_on_focus_change = false;
        let now = Instant::now();
        state.attention_gate.push(attention(10), now);
        state.poll_attention(now + Duration::from_millis(900));
        assert!(state.collapsed, "the switch stays an option");
    }

    #[test]
    fn no_reveal_without_autohide() {
        use std::time::Duration;
        let mut state = revealing_state();
        state.preferences.auto_hide = false;
        state.set_collapsed(false, Instant::now());
        let now = Instant::now();
        state.attention_gate.push(attention(10), now);
        state.poll_attention(now + Duration::from_millis(900));
        assert!(!state.collapsed);
        let deadline = state.hide_at.expect("expansion arms regardless");
        state.poll_hide(deadline + Duration::from_secs(1));
        assert!(!state.collapsed, "autohide off is the manual regime");
    }

    #[test]
    fn an_idle_summon_puts_itself_away() {
        use std::time::Duration;
        let mut state = revealing_state();
        let now = Instant::now();
        state.attention_gate.push(attention(10), now);
        state.poll_attention(now + Duration::from_millis(350));
        assert!(!state.collapsed);
        let deadline = state.hide_at.expect("expansion arms the countdown");
        state.poll_hide(now + HIDE_DELAY / 2);
        assert!(!state.collapsed, "the countdown has not elapsed yet");
        state.poll_hide(deadline);
        assert!(state.collapsed, "idle past the countdown collapses");
        assert!(state.hide_at.is_none(), "the countdown spent itself");
    }

    #[test]
    fn hover_suspends_the_countdown() {
        use std::time::Duration;
        let mut state = revealing_state();
        let now = Instant::now();
        state.attention_gate.push(attention(10), now);
        state.poll_attention(now + Duration::from_millis(350));
        let deadline = state.hide_at.expect("expansion arms the countdown");
        state.hovered = true;
        state.poll_hide(deadline + Duration::from_secs(1));
        assert!(!state.collapsed, "the pointer is on the pill");
    }

    #[test]
    fn manual_paths_clear_pending_and_countdown() {
        use std::time::Duration;
        let mut state = revealing_state();
        let now = Instant::now();
        state.attention_gate.push(attention(10), now);
        state.poll_attention(now + Duration::from_millis(350));
        assert!(!state.collapsed, "the settled switch reveals first");
        // The hotkey owns the pill now: collapsing by hand stands the gate
        // down, and expanding by hand re-arms only the countdown.
        state.toggle_collapse(now);
        assert!(state.collapsed);
        assert!(state.hide_at.is_none(), "manual hide spends the countdown");
        state.poll_attention(now + Duration::from_millis(900));
        assert!(state.collapsed, "a cancelled gate stays silent");
        state.toggle_collapse(now);
        assert!(!state.collapsed);
        let deadline = state.hide_at.expect("manual expansion is timed too");
        // Pointer parked far away: the countdown still puts it away.
        state.update_pointer(strip_global(&state, (-300.0, 200.0)), now);
        state.poll_hide(deadline);
        assert!(state.collapsed, "idle past the countdown collapses");

        // A press is interaction too: pending while collapsed, pressed outside
        // the strip, still collapsed past the deadline proves the stand-down.
        state.attention_gate.push(attention(12), now);
        state.press_at((4.0, 4.0));
        state.poll_attention(now + Duration::from_millis(900));
        assert!(state.collapsed, "the press stood the gate down");
    }

    /// A `ViewState` with the pill up and no gesture in flight, for tests that
    /// only need appearance and one hover.
    fn view_state(preferences: BarPreferences) -> ViewState {
        let display = crate::bar::layout::tests::display();
        let surface = BarSurfaceGeometry {
            width: 1200.0,
            notch: None,
            bias: NotchSide::Balanced,
        };
        let metrics = preferences.metrics();
        let mut state = ViewState::new(
            display,
            &Prepared {
                surface,
                metrics,
                preferences,
                panel_frame: Rect {
                    x: 0.0,
                    y: 100.0,
                    width: 1200.0,
                    height: 600.0,
                },
                screen_frame: Rect {
                    x: 0.0,
                    y: 0.0,
                    width: 1200.0,
                    height: 800.0,
                },
            },
        );
        state.can_focus_spaces = true;
        state.can_move_windows = true;
        state
    }

    fn up_with_labels_off() -> BarPreferences {
        BarPreferences {
            show_workspace_labels: false,
            auto_hide: false,
            ..BarPreferences::default()
        }
    }

    #[test]
    fn the_tooltip_appears_after_the_configured_hold() {
        use std::time::Duration;

        // Zero shows it on the frame the pointer lands: no hold at all.
        let mut immediate = view_state(BarPreferences {
            tooltip_delay_ms: 0,
            ..up_with_labels_off()
        });
        let now = Instant::now();
        immediate.update_hover(icon_centre(&immediate, 1), now);
        assert!(immediate.poll_tooltip(now), "no wait is configured");
        assert!(immediate.tooltip.is_some());

        // A configured hold is the threshold, and nothing else is.
        let mut slow = view_state(BarPreferences {
            tooltip_delay_ms: 1200,
            ..up_with_labels_off()
        });
        let now = Instant::now();
        slow.update_hover(icon_centre(&slow, 1), now);
        assert!(!slow.poll_tooltip(now + Duration::from_millis(1199)));
        assert!(slow.tooltip.is_none());
        assert!(slow.poll_tooltip(now + Duration::from_millis(1200)));
        assert_eq!(
            slow.tooltip.as_ref().map(|tip| tip.text.as_str()),
            Some("App 1 \u{2014} Window 1")
        );

        // The shipped 300ms hold still applies to an untouched configuration.
        let mut shipped = view_state(up_with_labels_off());
        let now = Instant::now();
        shipped.update_hover(icon_centre(&shipped, 1), now);
        assert!(!shipped.poll_tooltip(now + Duration::from_millis(299)));
        assert!(shipped.poll_tooltip(now + Duration::from_millis(300)));
    }

    #[test]
    fn the_render_frame_carries_the_appearance_it_was_configured_with() {
        let preferences = BarPreferences {
            hover_color: crate::util::Color::from_u8(0x10, 0x20, 0x30, 0x40),
            hover_corner_radius: 9.0,
            press_scale: 0.7,
            selection_fill_opacity: 0.8,
            tooltip_background_color: crate::util::Color::from_u8(0x50, 0x60, 0x70, 0x80),
            tooltip_foreground_color: crate::util::Color::from_u8(0x90, 0xA0, 0xB0, 0xFF),
            tooltip_corner_radius: 12.0,
            toolbar_icon_scale: 0.75,
            tooltip_delay_ms: 0,
            ..up_with_labels_off()
        };
        let mut state = view_state(preferences.clone());
        let now = Instant::now();
        state.update_hover(icon_centre(&state, 1), now);
        state.poll_tooltip(now);
        let frame = state.render_frame();
        assert!(frame.hover_wash.is_some(), "the icon is hovered");
        assert!(frame.tooltip.is_some(), "zero hold shows it at once");
        assert_eq!(frame.preferences.hover_color, preferences.hover_color);
        assert!((frame.preferences.hover_corner_radius - 9.0).abs() < f64::EPSILON);
        assert!((frame.preferences.press_scale - 0.7).abs() < f64::EPSILON);
        assert!((frame.preferences.selection_fill_opacity - 0.8).abs() < f64::EPSILON);
        assert_eq!(
            frame.preferences.tooltip_background_color,
            preferences.tooltip_background_color
        );
        assert_eq!(
            frame.preferences.tooltip_foreground_color,
            preferences.tooltip_foreground_color
        );
        assert!((frame.preferences.tooltip_corner_radius - 12.0).abs() < f64::EPSILON);
        assert!((frame.preferences.toolbar_icon_scale - 0.75).abs() < f64::EPSILON);

        // The held press carries the configured shrink with the same frame.
        let point = icon_centre(&state, 1);
        state.press_at(point);
        let frame = state.render_frame();
        assert!(frame.press_shrink.is_some(), "the press is drawn shrunk");
        assert!((frame.preferences.press_scale - 0.7).abs() < f64::EPSILON);
    }

    #[test]
    fn a_reloaded_appearance_repaints_without_moving_the_panel() {
        let displays = vec![crate::bar::layout::tests::display()];
        let mut bar = Bar::default();
        let mut surface = recording(&displays);
        bar.update(
            snapshot(displays.clone()),
            BarPreferences::default(),
            &mut surface,
        );
        let before = window_frame(&surface, 1);

        let appearance = BarPreferences {
            hover_color: crate::util::Color::from_u8(0xFF, 0x00, 0x00, 0x50),
            hover_corner_radius: 12.0,
            press_scale: 0.6,
            selection_fill_opacity: 0.9,
            tooltip_delay_ms: 0,
            tooltip_background_color: crate::util::Color::from_u8(0x00, 0xFF, 0x00, 0xC0),
            tooltip_foreground_color: crate::util::Color::from_u8(0x00, 0x00, 0xFF, 0xFF),
            tooltip_corner_radius: 14.0,
            toolbar_icon_scale: 0.9,
            ..BarPreferences::default()
        };
        bar.update(snapshot(displays.clone()), appearance.clone(), &mut surface);
        assert_eq!(
            window_frame(&surface, 1),
            before,
            "a reload repaints the Bar; it never resizes or moves its panel"
        );
        let frame = presented(&surface, 1);
        // The band comes from the observed menu bar, never from configuration.
        assert_eq!(frame.preferences, appearance.for_menu_height(24.0));
        assert_eq!(frame.tooltip, None);
    }

    fn icon_centre(state: &ViewState, window_id: i32) -> (f64, f64) {
        let visual = state
            .motion
            .presented
            .items
            .iter()
            .find(|visual| {
                matches!(
                    visual.item.kind,
                    ItemKind::Window { window_id: id, .. } if id == window_id
                )
            })
            .expect("the icon is drawn");
        let rect = visual.item.rect;
        (rect.x + rect.width / 2.0, rect.y + rect.height / 2.0)
    }

    #[test]
    fn hovering_an_icon_washes_it_and_holding_names_it() {
        use std::time::Duration;
        let (mut state, _) = drag_state();
        let now = Instant::now();
        let point = icon_centre(&state, 1);
        state.update_hover(point, now);
        assert!(state.hovered);
        assert!(
            matches!(state.hover_item, Some(HoverItem::Window(_))),
            "the icon is the hover target"
        );
        let icon_rect = state
            .motion
            .presented
            .items
            .iter()
            .find_map(|visual| {
                matches!(visual.item.kind, ItemKind::Window { window_id: 1, .. })
                    .then_some(visual.item.rect)
            })
            .expect("the icon is drawn");
        let frame = state.render_frame();
        let wash = frame.hover_wash.expect("icons get a wash");
        assert!(
            wash.x <= icon_rect.x && wash.width >= icon_rect.width,
            "the wash pads the icon: {wash:?}"
        );
        assert!(frame.tooltip.is_none(), "too early for the tooltip");
        assert!(!state.poll_tooltip(now + Duration::from_millis(299)));
        assert!(state.tooltip.is_none());
        assert!(state.poll_tooltip(now + Duration::from_millis(300)));
        let tooltip = state.tooltip.clone().expect("held hover names it");
        assert_eq!(tooltip.text, "App 1 \u{2014} Window 1");
        assert_eq!(tooltip.anchor, icon_rect);
        assert_eq!(state.render_frame().tooltip, Some(tooltip));
    }

    #[test]
    fn a_hover_change_marks_the_frame_dirty_on_its_own() {
        // Regression: the item comparison used to read the already-assigned
        // field, so a hover never presented until the tooltip flipped 300ms
        // later and wash and tooltip arrived together.
        let (mut state, _) = drag_state();
        let now = Instant::now();
        state.update_hover(icon_centre(&state, 1), now);
        assert!(state.advance(now), "landing on an icon presents at once");
        assert!(!state.advance(now), "a steady hover presents nothing new");
        state.update_hover(icon_centre(&state, 3), now);
        assert!(state.advance(now), "moving icons presents at once");
        state.update_hover((state.panel_rect().width + 50.0, 200.0), now);
        assert!(state.advance(now), "leaving presents at once");
    }

    #[test]
    fn moving_between_icons_restarts_the_tooltip_hold() {
        use std::time::Duration;
        let (mut state, _) = drag_state();
        let start = Instant::now();
        state.update_hover(icon_centre(&state, 1), start);
        state.update_hover(icon_centre(&state, 3), start + Duration::from_millis(290));
        // The second icon has only held 10ms: silence, not the first icon's name.
        assert!(!state.poll_tooltip(start + Duration::from_millis(300)));
        assert!(state.tooltip.is_none());
        assert!(state.poll_tooltip(start + Duration::from_millis(590)));
        assert_eq!(
            state.tooltip.as_ref().map(|tip| tip.text.as_str()),
            Some("App 3 \u{2014} Window 3")
        );
    }

    #[test]
    fn hovering_a_lane_names_the_space_but_washes_nothing() {
        use std::time::Duration;
        let (mut state, _) = drag_state();
        // Blank padding inside the lane: a Space hit, not a window hit.
        let lane = state
            .motion
            .presented
            .items
            .iter()
            .find_map(|visual| match &visual.item.kind {
                ItemKind::Space { space_id: 12, .. } => Some(visual.item.rect),
                _ => None,
            })
            .expect("space 12 is drawn");
        let now = Instant::now();
        state.update_hover((lane.x + 1.0, lane.y + 1.0), now);
        assert_eq!(state.hover_item, Some(HoverItem::Space(12)));
        assert!(
            state.render_frame().hover_wash.is_none(),
            "lanes never wash, icons do"
        );
        assert!(state.poll_tooltip(now + Duration::from_millis(300)));
        assert_eq!(
            state.tooltip.as_ref().map(|tip| tip.text.as_str()),
            Some("Space 3 \u{2014} click to switch")
        );
    }

    #[test]
    fn a_held_press_shrinks_the_icon_until_release_or_drag() {
        let (mut state, _) = drag_state();
        let point = icon_centre(&state, 1);
        state.press_at(point);
        let shrink = state.render_frame().press_shrink.expect("press shrinks");
        let icon = state
            .motion
            .presented
            .items
            .iter()
            .find(|visual| matches!(visual.item.kind, ItemKind::Window { window_id: 1, .. }))
            .unwrap();
        assert_eq!(shrink, icon.item.rect);
        // The drag taking over ends the shrink: the preview is the feedback now.
        state.drag_to((point.0 + 8.0, point.1 + 8.0), true);
        assert!(state.pressed.as_ref().is_some_and(|drag| drag.active));
        assert!(
            state.render_frame().press_shrink.is_none(),
            "an active drag replaces the shrink"
        );
        state.release_drag(point, true);
        assert!(
            state.render_frame().press_shrink.is_none(),
            "release takes it away"
        );
    }

    #[test]
    fn collapse_clears_hover_tooltip_and_press() {
        use std::time::Duration;
        let (mut state, point) = drag_state();
        let now = Instant::now();
        state.update_hover(icon_centre(&state, 1), now);
        state.press_at(point);
        state.poll_tooltip(now + Duration::from_millis(300));
        assert!(state.tooltip.is_some());
        state.set_collapsed(true, now);
        state.update_hover((0.0, 200.0), now);
        assert!(state.hover_item.is_none());
        assert!(state.tooltip.is_none());
        assert!(state.press_item.is_none());
        let frame = state.render_frame();
        assert!(frame.hover_wash.is_none());
        assert!(frame.press_shrink.is_none());
        assert!(frame.tooltip.is_none());
    }

    /// A Bar whose pill is narrower than its screen, so "on the top edge
    /// but outside the pill" exists. Starts collapsed with autohide on.
    fn strip_state() -> ViewState {
        let display = crate::bar::layout::tests::display();
        let preferences = BarPreferences {
            show_workspace_labels: false,
            ..BarPreferences::default()
        };
        assert!(preferences.auto_hide);
        let surface = BarSurfaceGeometry {
            width: 400.0,
            notch: None,
            bias: NotchSide::Balanced,
        };
        let state = ViewState::new(
            display,
            &Prepared {
                surface,
                metrics: preferences.metrics(),
                preferences,
                panel_frame: Rect {
                    x: 400.0,
                    y: 100.0,
                    width: 400.0,
                    height: 600.0,
                },
                screen_frame: Rect {
                    x: 0.0,
                    y: 0.0,
                    width: 1200.0,
                    height: 800.0,
                },
            },
        );
        assert!(state.collapsed, "autohide starts on the strip");
        state
    }

    /// Viewport points back to the global pointer the adapter would read.
    fn strip_global(state: &ViewState, point: (f64, f64)) -> (f64, f64) {
        let frame = state.panel_frame;
        (frame.x + point.0, frame.y + frame.height - point.1)
    }

    #[test]
    fn a_top_edge_slam_outside_the_pill_summons_it() {
        let mut state = strip_state();
        let now = Instant::now();
        // Local x is panel-relative: the screen starts 400pt left of the
        // pill, so -350 is on the top edge far outside it.
        state.update_hover((-350.0, 1.0), now);
        assert!(!state.collapsed, "the full-width strip expands");
        assert!(state.hovered);
        assert!(state.hide_at.is_some(), "summoning arms the one countdown");
    }

    #[test]
    fn a_summoned_pill_waits_on_the_strip_but_dies_off_it() {
        let mut state = strip_state();
        let now = Instant::now();
        state.update_hover((-350.0, 1.0), now);
        assert!(!state.collapsed);
        // Still up on the top edge outside the pill: no flap.
        state.update_pointer(strip_global(&state, (-300.0, 1.0)), now);
        assert!(!state.collapsed, "stays while the pointer works the edge");
        assert!(!state.hovered, "outside the pill, but in the strip");
        // Abandoning the strip: the countdown, not the edge, puts it away.
        state.update_pointer(strip_global(&state, (-300.0, 200.0)), now);
        assert!(!state.collapsed, "leaving re-arms instead of collapsing");
        let deadline = state.hide_at.expect("leaving re-arms");
        state.poll_hide(now + HIDE_DELAY / 2);
        assert!(!state.collapsed);
        state.poll_hide(deadline);
        assert!(state.collapsed, "idle past the countdown collapses");
    }

    #[test]
    fn visiting_suspends_the_countdown_until_leaving() {
        let mut state = strip_state();
        let now = Instant::now();
        state.update_hover((-350.0, 1.0), now);
        let pill_middle = state.panel_rect().width / 2.0;
        let pill_height = state.panel_rect().height;
        state.update_pointer(strip_global(&state, (pill_middle, pill_height - 1.0)), now);
        assert!(!state.collapsed);
        assert!(
            state.hide_at.is_none(),
            "the pointer owns the pill: countdown suspended"
        );
        // Back up to the edge outside the pill: it stays, off the strip the
        // countdown decides.
        state.update_pointer(strip_global(&state, (-300.0, 1.0)), now);
        assert!(!state.collapsed, "a visited pill survives the edge");
        state.update_pointer(strip_global(&state, (pill_middle, pill_height + 50.0)), now);
        assert!(!state.collapsed, "leaving re-arms instead of collapsing");
        let deadline = state.hide_at.expect("leaving re-arms");
        state.poll_hide(deadline);
        assert!(state.collapsed, "idle past the countdown collapses");
    }

    #[test]
    fn a_hotkey_expansion_hides_without_a_visit() {
        let mut state = strip_state();
        let now = Instant::now();
        state.toggle_collapse(now);
        assert!(!state.collapsed);
        // Pointer far from everything and never visiting: the unified
        // countdown still puts it away, unlike the old wait-for-a-visit rule.
        state.update_pointer(strip_global(&state, (-300.0, 200.0)), now);
        assert!(!state.collapsed, "the countdown has not elapsed yet");
        let deadline = state.hide_at.expect("manual expansion is timed");
        state.poll_hide(deadline);
        assert!(state.collapsed, "idle past the countdown collapses");
    }

    #[test]
    fn hovering_the_sliver_expands_and_leaving_puts_it_away() {
        let (mut state, _) = drag_state();
        state.preferences.auto_hide = true;
        state.set_collapsed(true, Instant::now());
        let now = Instant::now();
        let middle = state.panel_rect().width / 2.0;
        // Touching the sliver brings the pill back at once: no reveal click.
        state.update_hover((middle, 1.0), now);
        assert!(!state.collapsed, "hover expands");
        assert!(state.hovered, "the pointer is on the pill");
        // The harness panel frame is a stand-in: map viewport points back to
        // the global pointer the adapter would have read.
        let frame = state.panel_frame;
        let global = |point: (f64, f64)| (frame.x + point.0, frame.y + frame.height - point.1);
        let pill_height = state.panel_rect().height;
        // Still on the pill: nothing happens.
        state.update_pointer(global((middle, pill_height - 1.0)), now);
        assert!(!state.collapsed);
        // Leaving the pill re-arms the one countdown instead of collapsing:
        // the countdown, not the edge, puts it away.
        state.update_pointer(global((middle, pill_height + 50.0)), now);
        assert!(!state.collapsed, "leaving re-arms instead of collapsing");
        assert!(!state.hovered);
        let deadline = state.hide_at.expect("leaving re-arms");
        state.poll_hide(deadline);
        assert!(state.collapsed, "idle past the countdown collapses");

        // A hotkey expansion with the pointer already elsewhere also waits
        // out the countdown rather than collapsing at once.
        state.set_collapsed(false, now);
        state.update_pointer(global((middle, pill_height + 50.0)), now);
        assert!(!state.collapsed);
        let deadline = state.hide_at.expect("expansion arms the countdown");
        state.poll_hide(deadline);
        assert!(state.collapsed, "idle past the countdown collapses");
    }

    #[test]
    fn leaving_does_not_collapse_when_autohide_is_off() {
        let (mut state, _) = drag_state();
        assert!(!state.preferences.auto_hide);
        let now = Instant::now();
        let frame = state.panel_frame;
        let middle = state.panel_rect().width / 2.0;
        let pill_height = state.panel_rect().height;
        let global = |point: (f64, f64)| (frame.x + point.0, frame.y + frame.height - point.1);
        state.update_pointer(global((middle, pill_height - 1.0)), now);
        assert!(state.hovered);
        state.update_pointer(global((middle, pill_height + 50.0)), now);
        assert!(!state.collapsed, "only the hotkey puts it away");
    }

    #[test]
    fn autohide_starts_collapsed_and_manual_starts_expanded() {
        let (hiding, _) = drag_state();
        assert!(!hiding.collapsed, "this harness opts out of autohide");
        let display = crate::bar::layout::tests::display();
        let preferences = BarPreferences::default();
        assert!(preferences.auto_hide, "autohide is the shipped default");
        let hiding = ViewState::new(
            display,
            &Prepared {
                surface: BarSurfaceGeometry {
                    width: 1200.0,
                    notch: None,
                    bias: NotchSide::Balanced,
                },
                metrics: preferences.metrics(),
                preferences,
                panel_frame: Rect {
                    x: 0.0,
                    y: 100.0,
                    width: 1200.0,
                    height: 600.0,
                },
                screen_frame: Rect {
                    x: 0.0,
                    y: 0.0,
                    width: 1200.0,
                    height: 800.0,
                },
            },
        );
        assert!(hiding.collapsed, "autohide starts on the sliver");
        assert!(
            (hiding.chrome.progress() - 0.0).abs() < f64::EPSILON,
            "already gone on the first frame"
        );
    }

    #[test]
    fn a_window_in_another_space_is_clicked_and_dragged_like_one_here() {
        // Space 12 is not the one macOS is showing, and with
        // `bar.collapse_inactive_spaces` off its windows are drawn, so they are
        // aimed at rather than treated as one "take me there" target.
        let (mut state, _) = drag_state();
        let point_of = |state: &ViewState, window_id: i32| {
            let visual = state
                .motion
                .presented
                .items
                .iter()
                .find(|visual| {
                    matches!(
                        visual.item.kind,
                        ItemKind::Window {
                            window_id: id,
                            space_id: 12,
                            ..
                        } if id == window_id
                    )
                })
                .expect("a window drawn in the inactive Space");
            (
                visual.item.rect.x + visual.item.rect.width / 2.0,
                visual.item.rect.y + visual.item.rect.height / 2.0,
            )
        };
        let point = point_of(&state, 7);

        // Pressing starts a drag, so the release decides what it meant. Which
        // member of a stacked column is on top is the layout's business: take
        // the one the press actually grabbed.
        assert!(state.press_at(point).is_none());
        let pressed = state
            .pressed
            .clone()
            .expect("a drag can start in any Space that draws its windows");
        assert_eq!(pressed.space_id, 12);
        let window_id = pressed.window_id;
        assert_eq!(
            state.release_drag(point, true),
            Some(Action::FocusWindowInSpace {
                window_id,
                space_id: 12,
            }),
            "a click there has to say which Space to go to"
        );

        // With inactive Spaces collapsed the same card is the Space: a deck
        // shows what is in a Space, it is not a set of separate targets.
        state.preferences.collapse_inactive_spaces = true;
        reload_metrics(&mut state);
        state.relayout();
        let point = point_of(&state, window_id);
        assert_eq!(
            state.press_at(point),
            Some(Action::FocusSpace { space_id: 12 }),
            "the press switches Spaces"
        );
        assert!(state.pressed.is_none(), "a deck card is not a drag handle");
    }

    #[test]
    fn no_space_sits_inside_the_notch_gap() {
        let (mut state, _) = drag_state();
        let pill = state.panel_rect();
        state.surface.notch = Some(Rect {
            x: 500.0,
            y: 0.0,
            width: 180.0,
            height: pill.height,
        });
        reload_metrics(&mut state);
        state.relayout();
        assert!(!state.layout.spans.is_empty(), "there are Spaces to place");

        let gap = state
            .surface
            .keep_out(state.metrics.horizontal_padding)
            .expect("a notched surface keeps a gap");
        for span in &state.layout.spans {
            let left_of_it = span.rect.x + span.rect.width <= gap.x + f64::EPSILON;
            let right_of_it = span.rect.x >= gap.x + gap.width - f64::EPSILON;
            assert!(
                left_of_it || right_of_it,
                "Space {} ({:?}) sits inside the gap {gap:?}",
                span.space_id,
                span.rect
            );
        }
    }

    #[test]
    fn the_collapsed_sliver_is_one_target_across_the_notch() {
        let (mut state, _) = drag_state();
        let pill = state.panel_rect();
        state.surface.notch = Some(Rect {
            x: 500.0,
            y: 0.0,
            width: 180.0,
            height: pill.height,
        });
        state.set_collapsed(true, Instant::now());
        let sliver = state.sliver_rect();
        assert!(
            (sliver.width - pill.width).abs() < f64::EPSILON,
            "the sliver is the pill's full width, notch or not"
        );
        // The middle of the sliver sits in front of the camera housing, where
        // there are no pixels to see it — but it is still one target, because
        // the visible ends and the invisible middle expand the same pill.
        assert!(
            state
                .press_at((sliver.x + sliver.width / 2.0, sliver.y + 1.0))
                .is_none()
        );
        assert!(!state.collapsed, "the sliver expands the Bar");
    }

    #[test]
    fn overlapping_stack_hit_testing_follows_focused_paint_layer() {
        let mut display = crate::bar::layout::tests::display();
        let now = Instant::now();
        let initial = BarLayout::resolve(&display, 1200.0);
        let mut motion = BarMotion::new(&initial, now);
        for (step, focused) in [Some(2), None, Some(1)].into_iter().enumerate() {
            for window in &mut display.spaces[1].columns[0].items {
                window.focused = focused == Some(window.id);
            }
            let target = BarLayout::resolve(&display, 1200.0);
            let start = now + std::time::Duration::from_millis(u64::try_from(step).unwrap() * 100);
            motion.retarget(&target, start);
            motion.advance(start + std::time::Duration::from_millis(50));
            let hits = motion.presented.interaction_layout(&target);
            let front = hits
                .items
                .iter()
                .rev()
                .find(|item| {
                    matches!(
                        item.kind,
                        ItemKind::Window {
                            space_id: 11,
                            column_window_id: Some(1),
                            ..
                        }
                    )
                })
                .unwrap();
            let point = (
                front.rect.x + front.rect.width / 2.0,
                front.rect.y + front.rect.height / 2.0,
            );
            let hit = window_at(&hits, point).unwrap();
            assert!(
                matches!(hit.kind, ItemKind::Window { window_id, column_window_id: Some(1), .. } if window_id == focused.unwrap_or(1))
            );
            let exposed_top =
                window_at(&hits, (front.rect.x + front.rect.width / 2.0, 7.0)).unwrap();
            assert!(matches!(
                exposed_top.kind,
                ItemKind::Window { window_id: 1, .. }
            ));
            assert_eq!(
                display.spaces[1].columns[0]
                    .items
                    .iter()
                    .map(|window| window.id)
                    .collect::<Vec<_>>(),
                vec![1, 2]
            );
        }
    }

    /// An in-memory [`BarSurface`] that records every effect and replays queued
    /// inputs, so the seam is exercised without a window server.
    #[derive(Default)]
    struct RecordingSurface {
        geometries: HashMap<u32, BarScreenGeometry>,
        ensured: Vec<(u32, Rect)>,
        removed: Vec<u32>,
        presents: Vec<(u32, RenderFrame)>,
        interactive: Vec<(u32, bool)>,
        toolbars: Vec<(u32, Vec<Action>, bool)>,
        highlights: Vec<(u32, Option<Action>)>,
        /// Every change to the overview hide state.
        overview_hidden: Vec<bool>,
        previews: Vec<u32>,
        hidden_previews: Vec<u32>,
        pointer: (f64, f64),
        mouse_button_down: bool,
        inputs: Vec<BarInput>,
        on_chrome: bool,
    }

    impl BarSurface for RecordingSurface {
        fn screen_geometry(
            &self,
            display: &BarDisplay,
            _preferences: &BarPreferences,
        ) -> Option<BarScreenGeometry> {
            self.geometries.get(&display.id).copied()
        }

        fn poll(&mut self) -> BarPoll {
            BarPoll {
                pointer: self.pointer,
                mouse_button_down: self.mouse_button_down,
                inputs: std::mem::take(&mut self.inputs),
            }
        }

        fn pointer_is_on_chrome(&self) -> bool {
            self.on_chrome
        }

        fn ensure_panel(&mut self, display_id: u32, _preferences: &BarPreferences, frame: Rect) {
            self.ensured.push((display_id, frame));
        }

        fn remove_panel(&mut self, display_id: u32) {
            self.removed.push(display_id);
        }

        fn present(&mut self, display_id: u32, frame: &RenderFrame) {
            self.presents.push((display_id, frame.clone()));
        }

        fn set_interactive(&mut self, display_id: u32, interactive: bool) {
            self.interactive.push((display_id, interactive));
        }

        fn sync_toolbar(
            &mut self,
            display_id: u32,
            _preferences: &BarPreferences,
            _origin: f64,
            _slide: f64,
            buttons: &[ToolbarButton],
            hidden: bool,
        ) {
            self.toolbars.push((
                display_id,
                buttons.iter().map(|button| button.action.clone()).collect(),
                hidden,
            ));
        }

        fn set_overview_hidden(&mut self, hidden: bool) {
            self.overview_hidden.push(hidden);
        }

        fn set_button_highlight(&mut self, display_id: u32, action: Option<Action>) {
            self.highlights.push((display_id, action));
        }

        fn show_drag_preview(&mut self, display_id: u32, _preview: &DragPreview) {
            self.previews.push(display_id);
        }

        fn hide_drag_preview(&mut self, display_id: u32) {
            self.hidden_previews.push(display_id);
        }
    }

    fn geometry() -> BarScreenGeometry {
        BarScreenGeometry {
            frame: Rect {
                x: 0.0,
                y: 0.0,
                width: 1200.0,
                height: 800.0,
            },
            visible_frame: Rect {
                x: 0.0,
                y: 0.0,
                width: 1200.0,
                height: 776.0,
            },
            safe_area_top: 0.0,
            menu_bar_thickness: 24.0,
            notch_left: Rect::default(),
            notch_right: Rect::default(),
            label_width: 0.0,
        }
    }

    fn snapshot(displays: Vec<BarDisplay>) -> BarSnapshot {
        BarSnapshot {
            can_focus_spaces: true,
            can_move_windows: true,
            overview_active: false,
            displays,
        }
    }

    /// A second display whose Space ids differ from the first, so a routing
    /// mistake cannot hide behind identical geometry.
    fn second_display() -> BarDisplay {
        let mut display = crate::bar::layout::tests::display();
        display.id = 2;
        display.active = false;
        display.spaces[0].id = 20;
        display.spaces[1].id = 21;
        display.spaces[2].id = 22;
        display
    }

    /// Preferences with the pill up: interaction tests drive presses, drags
    /// and hover on the expanded Bar, which autohide would start collapsed.
    fn expanded() -> BarPreferences {
        BarPreferences {
            auto_hide: false,
            ..BarPreferences::default()
        }
    }

    fn recording(displays: &[BarDisplay]) -> RecordingSurface {
        let mut surface = RecordingSurface::default();
        for display in displays {
            surface.geometries.insert(display.id, geometry());
        }
        surface
    }

    fn window_frame(surface: &RecordingSurface, display_id: u32) -> Rect {
        surface
            .ensured
            .iter()
            .rev()
            .find(|(id, _)| *id == display_id)
            .unwrap()
            .1
    }

    fn presented(surface: &RecordingSurface, display_id: u32) -> RenderFrame {
        surface
            .presents
            .iter()
            .rev()
            .find(|(id, _)| *id == display_id)
            .unwrap()
            .1
            .clone()
    }

    /// Viewport coordinates (Y-down, origin at the panel's top-left) into the
    /// global coordinates the adapter reads the pointer in.
    fn to_global(frame: Rect, local: (f64, f64)) -> (f64, f64) {
        (frame.x + local.0, frame.y + frame.height - local.1)
    }

    fn icon_point(frame: &RenderFrame, window_id: i32) -> (f64, f64) {
        let rect = frame
            .presentation
            .items
            .iter()
            .find(|visual| matches!(visual.item.kind, ItemKind::Window { window_id: id, .. } if id == window_id))
            .unwrap()
            .item
            .rect;
        (rect.x + 2.0, rect.y + 2.0)
    }

    #[test]
    fn update_keeps_one_panel_per_display_and_removes_the_vanished() {
        let displays = vec![crate::bar::layout::tests::display(), second_display()];
        let mut bar = Bar::default();
        let mut surface = recording(&displays);
        bar.update(
            snapshot(displays.clone()),
            BarPreferences::default(),
            &mut surface,
        );
        assert_eq!(
            surface
                .ensured
                .iter()
                .map(|(id, _)| *id)
                .collect::<Vec<_>>(),
            vec![1, 2]
        );
        bar.update(
            snapshot(vec![second_display()]),
            BarPreferences::default(),
            &mut surface,
        );
        assert_eq!(surface.removed, vec![1]);
    }

    #[test]
    fn toggle_collapse_presents_only_the_active_display() {
        let displays = vec![crate::bar::layout::tests::display(), second_display()];
        let mut bar = Bar::default();
        let mut surface = recording(&displays);
        bar.update(snapshot(displays), BarPreferences::default(), &mut surface);
        surface.presents.clear();
        bar.toggle_collapse(Instant::now(), &mut surface);
        assert_eq!(
            surface
                .presents
                .iter()
                .map(|(id, _)| *id)
                .collect::<Vec<_>>(),
            vec![1]
        );
    }

    #[test]
    fn a_secondary_displays_input_routes_to_its_own_state() {
        let displays = vec![crate::bar::layout::tests::display(), second_display()];
        let mut bar = Bar::default();
        let mut surface = recording(&displays);
        bar.update(snapshot(displays), expanded(), &mut surface);
        let frame = window_frame(&surface, 2);
        let render = presented(&surface, 2);
        let space = render.presentation.space_rect(20).unwrap();
        let point = (space.x + space.width / 2.0, 2.0);
        surface.pointer = to_global(frame, point);
        surface.inputs.push(BarInput::Press {
            display_id: 2,
            point,
        });
        let outcome = bar.animate(Instant::now(), &mut surface);
        assert_eq!(
            outcome.actions,
            vec![Action::FocusSpace { space_id: 20 }],
            "the press belongs to display 2, not active_display()"
        );
    }

    #[test]
    fn a_window_press_starts_a_drag_and_the_release_returns_its_action() {
        let displays = vec![crate::bar::layout::tests::display()];
        let mut bar = Bar::default();
        let mut surface = recording(&displays);
        bar.update(snapshot(displays), expanded(), &mut surface);
        let frame = window_frame(&surface, 1);
        let render = presented(&surface, 1);
        let point = icon_point(&render, 1);
        surface.pointer = to_global(frame, point);
        surface.inputs.push(BarInput::Press {
            display_id: 1,
            point,
        });
        let started = bar.animate(Instant::now(), &mut surface);
        assert!(started.actions.is_empty(), "a press does not dispatch yet");
        surface.inputs.push(BarInput::Release {
            display_id: 1,
            point,
        });
        let released = bar.animate(Instant::now(), &mut surface);
        assert_eq!(released.actions, vec![Action::FocusWindow { window_id: 1 }]);
    }

    #[test]
    fn a_toolbar_activate_returns_its_action_and_no_input_is_silently_dropped() {
        let displays = vec![crate::bar::layout::tests::display()];
        let mut bar = Bar::default();
        let mut surface = recording(&displays);
        bar.update(snapshot(displays), BarPreferences::default(), &mut surface);
        surface.inputs.push(BarInput::Activate {
            display_id: 1,
            action: Action::MissionControl,
        });
        let outcome = bar.animate(Instant::now(), &mut surface);
        assert_eq!(outcome.actions, vec![Action::MissionControl]);

        surface.inputs.push(BarInput::Cancel { display_id: 1 });
        assert!(bar.animate(Instant::now(), &mut surface).actions.is_empty());
    }

    #[test]
    fn an_invalid_release_returns_no_action_and_clears_nothing() {
        let displays = vec![crate::bar::layout::tests::display()];
        let mut bar = Bar::default();
        let mut surface = recording(&displays);
        bar.update(snapshot(displays), BarPreferences::default(), &mut surface);
        surface.inputs.push(BarInput::Release {
            display_id: 1,
            point: (2.0, 2.0),
        });
        assert!(bar.animate(Instant::now(), &mut surface).actions.is_empty());
    }

    #[test]
    fn sync_toolbar_receives_the_configured_buttons_and_hidden_flag() {
        let displays = vec![crate::bar::layout::tests::display()];
        let mut bar = Bar::default();
        let mut surface = recording(&displays);
        bar.update(snapshot(displays), expanded(), &mut surface);
        let (display_id, buttons, hidden) = surface.toolbars.last().unwrap();
        assert_eq!(*display_id, 1);
        assert_eq!(buttons, &vec![Action::MissionControl, Action::ShowDesktop]);
        assert!(!hidden, "an expanded Bar keeps its toolbar");
    }

    #[test]
    fn set_interactive_tracks_the_pointer_on_the_band() {
        let displays = vec![crate::bar::layout::tests::display()];
        let mut bar = Bar::default();
        let mut surface = recording(&displays);
        bar.update(snapshot(displays), expanded(), &mut surface);
        let frame = window_frame(&surface, 1);
        let render = presented(&surface, 1);
        let band = render.band;
        let local = (band.x + band.width / 2.0, band.y + band.height / 2.0);
        surface.pointer = to_global(frame, local);
        bar.animate(Instant::now(), &mut surface);
        assert_eq!(surface.interactive.last(), Some(&(1, true)));
    }

    #[test]
    fn set_button_highlight_follows_the_pointer_onto_a_button() {
        let displays = vec![crate::bar::layout::tests::display()];
        let mut bar = Bar::default();
        let mut surface = recording(&displays);
        bar.update(snapshot(displays), expanded(), &mut surface);
        let frame = window_frame(&surface, 1);
        let render = presented(&surface, 1);
        let origin = render.presentation.toolbar_origin;
        let button = toolbar::configured_buttons(render.presentation.height, true, true)
            .into_iter()
            .next()
            .unwrap();
        let local = (
            origin + button.rect.x + button.rect.width / 2.0,
            button.rect.y + button.rect.height / 2.0,
        );
        surface.pointer = to_global(frame, local);
        bar.animate(Instant::now(), &mut surface);
        assert_eq!(
            surface.highlights.last(),
            Some(&(1, Some(Action::MissionControl)))
        );
    }

    #[test]
    fn an_overview_hides_the_bar_instead_of_leaving_a_dead_toolbar() {
        // Mission Control's own Spaces strip spans the band and takes clicks
        // there, so a Bar drawn over it is a control the user can see but not
        // use: clicking its Mission Control icon lands on whichever Space
        // thumbnail is behind it and switches Space. The Bar steps out of the
        // way for as long as the overview is up.
        let displays = vec![crate::bar::layout::tests::display()];
        let mut bar = Bar::default();
        let mut surface = recording(&displays);
        let mut snapshot = snapshot(displays);
        snapshot.overview_active = true;
        bar.update(snapshot, BarPreferences::default(), &mut surface);
        assert_eq!(
            surface.overview_hidden.last(),
            Some(&true),
            "the overview owns the band, so no Bar is drawn on it"
        );
        bar.animate(Instant::now(), &mut surface);
        assert_eq!(
            surface.overview_hidden.last(),
            Some(&true),
            "and it stays hidden while the overview is up"
        );
    }

    #[test]
    fn the_bar_comes_back_when_the_overview_closes() {
        // The hide is republished every frame, so closing the overview restores
        // the Bar on that same update rather than waiting for a heartbeat.
        let displays = vec![crate::bar::layout::tests::display()];
        let mut bar = Bar::default();
        let mut surface = recording(&displays);
        let mut view = snapshot(displays.clone());
        view.overview_active = true;
        bar.update(view, BarPreferences::default(), &mut surface);
        assert_eq!(surface.overview_hidden.last(), Some(&true));

        bar.update(snapshot(displays), BarPreferences::default(), &mut surface);
        assert_eq!(
            surface.overview_hidden.last(),
            Some(&false),
            "with the overview gone the Bar is drawn again"
        );
    }

    #[test]
    fn an_overview_on_any_display_hides_every_bar() {
        // The overview is a property of the desktop, not of the display the
        // pointer is on, so a second screen's Bar hides too.
        let displays = vec![crate::bar::layout::tests::display(), second_display()];
        let mut bar = Bar::default();
        let mut surface = recording(&displays);
        let mut snapshot = snapshot(displays);
        snapshot.overview_active = true;
        bar.update(snapshot, BarPreferences::default(), &mut surface);
        assert_eq!(surface.overview_hidden.last(), Some(&true));
    }

    #[test]
    fn a_drag_begin_shows_the_preview_and_the_release_hides_it() {
        let displays = vec![crate::bar::layout::tests::display()];
        let mut bar = Bar::default();
        let mut surface = recording(&displays);
        bar.update(snapshot(displays), expanded(), &mut surface);
        let frame = window_frame(&surface, 1);
        let render = presented(&surface, 1);
        let start = icon_point(&render, 1);
        let moved = (start.0 + 8.0, start.1 + 8.0);
        surface.pointer = to_global(frame, moved);
        surface.inputs.push(BarInput::Press {
            display_id: 1,
            point: start,
        });
        bar.animate(Instant::now(), &mut surface);
        surface.inputs.push(BarInput::Drag {
            display_id: 1,
            point: moved,
        });
        bar.animate(Instant::now(), &mut surface);
        assert!(surface.previews.contains(&1), "a live drag shows a preview");
        surface.inputs.push(BarInput::Release {
            display_id: 1,
            point: moved,
        });
        bar.animate(Instant::now(), &mut surface);
        assert!(
            surface.hidden_previews.contains(&1),
            "the release takes the preview away"
        );
    }

    /// The pending half of a Space handover: the icon is still drawn where it
    /// was, and it is not a target, because the only id available for it names a
    /// surface that is gone.
    #[test]
    fn an_unresolved_icon_paints_but_dispatches_no_command() {
        let mut displays = vec![crate::bar::layout::tests::display()];
        displays[0].spaces[1].columns[0].items[0].native_operable = false;
        let mut bar = Bar::default();
        let mut surface = recording(&displays);
        bar.update(
            snapshot(displays.clone()),
            BarPreferences::default(),
            &mut surface,
        );
        // Start expanded: a press past the 2pt strip cannot reach a collapsed
        // Bar at all (its window is transparent there), so driving the icon
        // path first needs the pill up.
        bar.toggle_collapse(Instant::now(), &mut surface);
        let frame = window_frame(&surface, 1);
        let render = presented(&surface, 1);
        let point = icon_point(&render, 1);

        for input in [
            BarInput::Press {
                display_id: 1,
                point,
            },
            BarInput::Release {
                display_id: 1,
                point,
            },
        ] {
            surface.pointer = to_global(frame, point);
            surface.inputs.push(input);
            assert!(
                bar.animate(Instant::now(), &mut surface).actions.is_empty(),
                "an unresolved icon must not dispatch a stale native id"
            );
        }

        // A Space with no window to show is still reachable by clicking its
        // blank padding, which is a Space action and not a window command.
        let space = render
            .presentation
            .space_rect(displays[0].spaces[1].id)
            .unwrap();
        let blank = (space.x + space.width - 1.0, 1.0);
        surface.pointer = to_global(frame, blank);
        surface.inputs.push(BarInput::Press {
            display_id: 1,
            point: blank,
        });
        assert_eq!(
            bar.animate(Instant::now(), &mut surface).actions,
            vec![Action::FocusSpace {
                space_id: displays[0].spaces[1].id
            }],
            "the Space itself is still a target"
        );
    }

    /// A gesture that started on a live window must not survive the window
    /// becoming unresolved: its captured id may not be commanded afterwards.
    #[test]
    fn an_in_flight_drag_is_cancelled_when_its_window_loses_its_surface() {
        let displays = vec![crate::bar::layout::tests::display()];
        let mut bar = Bar::default();
        let mut surface = recording(&displays);
        bar.update(snapshot(displays.clone()), expanded(), &mut surface);
        let frame = window_frame(&surface, 1);
        let render = presented(&surface, 1);
        let point = icon_point(&render, 1);
        surface.pointer = to_global(frame, point);
        surface.inputs.push(BarInput::Press {
            display_id: 1,
            point,
        });
        bar.animate(Instant::now(), &mut surface);
        assert!(
            bar.displays.get(&1).unwrap().pressed.is_some(),
            "the press started a gesture"
        );

        let mut suspended = displays.clone();
        suspended[0].spaces[1].columns[0].items[0].native_operable = false;
        bar.update(snapshot(suspended), expanded(), &mut surface);
        assert!(
            bar.displays.get(&1).unwrap().pressed.is_none(),
            "the gesture ends when its window stops being a native target"
        );

        surface.inputs.push(BarInput::Release {
            display_id: 1,
            point,
        });
        assert!(
            bar.animate(Instant::now(), &mut surface).actions.is_empty(),
            "no stale command survives the cancellation"
        );
    }

    /// The paired handover's other half: the same window comes back operable
    /// under a new native id, and the icon commands the new id.
    #[test]
    fn a_rebound_window_commands_its_new_native_id() {
        let displays = vec![crate::bar::layout::tests::display()];
        let mut bar = Bar::default();
        let mut surface = recording(&displays);
        bar.update(snapshot(displays.clone()), expanded(), &mut surface);

        let mut rebound = displays.clone();
        rebound[0].spaces[1].columns[0].items[0].id = 22;
        bar.update(snapshot(rebound), expanded(), &mut surface);
        let frame = window_frame(&surface, 1);
        let render = presented(&surface, 1);
        let point = icon_point(&render, 22);
        surface.pointer = to_global(frame, point);
        surface.inputs.push(BarInput::Press {
            display_id: 1,
            point,
        });
        bar.animate(Instant::now(), &mut surface);
        surface.inputs.push(BarInput::Release {
            display_id: 1,
            point,
        });
        assert_eq!(
            bar.animate(Instant::now(), &mut surface).actions,
            vec![Action::FocusWindow { window_id: 22 }],
            "a click after the rebind addresses the surface the window now has"
        );
    }

    /// AC-1: the authoritative band decides the drawn panel even when the
    /// screen's own observations disagree.
    #[test]
    fn the_authoritative_band_decides_the_drawn_panel() {
        let mut bar = Bar::default();
        let mut surface = RecordingSurface::default();
        surface.geometries.insert(1, contradictory_geometry());
        bar.update(
            snapshot(vec![band_display(Some(24))]),
            BarPreferences::default(),
            &mut surface,
        );
        let render = presented(&surface, 1);
        assert!((render.preferences.height - 24.0).abs() < f64::EPSILON);
        assert!(
            (render.band.height - 24.0).abs() < f64::EPSILON,
            "the drawn panel is the authoritative band, not the native inset"
        );
    }

    /// AC-2: the fallback composes both observations, and `Some(0)` is
    /// authoritative — it must not fall back to the status-bar thickness.
    #[test]
    fn the_fallback_composes_and_some_zero_is_authoritative() {
        // ① band=None, inset 24, safe_top 0, thickness 22 → 24.
        let mut bar = Bar::default();
        let mut surface = RecordingSurface::default();
        surface.geometries.insert(1, split_geometry());
        bar.update(
            snapshot(vec![band_display(None)]),
            BarPreferences::default(),
            &mut surface,
        );
        assert!((presented(&surface, 1).preferences.height - 24.0).abs() < f64::EPSILON);

        // ② band=None, inset 0, safe_top 0 → the status-bar floor, 22.
        let flat = BarScreenGeometry {
            visible_frame: Rect {
                y: 0.0,
                height: 800.0,
                ..split_geometry().frame
            },
            ..split_geometry()
        };
        let mut bar = Bar::default();
        let mut surface = RecordingSurface::default();
        surface.geometries.insert(1, flat);
        bar.update(
            snapshot(vec![band_display(None)]),
            BarPreferences::default(),
            &mut surface,
        );
        assert!((presented(&surface, 1).preferences.height - 22.0).abs() < f64::EPSILON);

        // ③ band=Some(0): authoritative zero, drawn as the envelope's 18.
        let mut bar = Bar::default();
        let mut surface = RecordingSurface::default();
        surface.geometries.insert(1, split_geometry());
        let logs = Messages::default();
        tracing::subscriber::with_default(
            tracing_subscriber::registry().with(logs.clone()),
            || {
                bar.update(
                    snapshot(vec![band_display(Some(0))]),
                    BarPreferences::default(),
                    &mut surface,
                );
            },
        );
        assert!(
            (presented(&surface, 1).preferences.height - 18.0).abs() < f64::EPSILON,
            "Some(0) must not fall back to 22 or 24"
        );
        assert_eq!(split_warns(&logs), 1);
    }

    /// AC-4 (Bar leg): the layout band is exact, but the drawn band is clamped
    /// to the `[18, 64]` drawing envelope, and each split is warned once.
    #[test]
    fn the_drawn_band_is_clamped_to_the_drawing_envelope() {
        for (band, drawn) in [(12, 18.0), (70, 64.0)] {
            let mut bar = Bar::default();
            let mut surface = RecordingSurface::default();
            surface.geometries.insert(1, split_geometry());
            let logs = Messages::default();
            tracing::subscriber::with_default(
                tracing_subscriber::registry().with(logs.clone()),
                || {
                    bar.update(
                        snapshot(vec![band_display(Some(band))]),
                        BarPreferences::default(),
                        &mut surface,
                    );
                },
            );
            assert!((presented(&surface, 1).preferences.height - drawn).abs() < f64::EPSILON);
            assert_eq!(
                split_warns(&logs),
                1,
                "band {band} splits from its drawn value"
            );
        }
    }

    /// AC-13: the split warning is idempotent across rounds, and every branch
    /// that ends a split clears its signature so a later one is re-logged.
    #[test]
    fn the_split_warning_is_idempotent_and_clears_its_signature() {
        let mut bar = Bar::default();
        let mut surface = RecordingSurface::default();
        surface.geometries.insert(1, split_geometry());
        let logs = Messages::default();
        tracing::subscriber::with_default(
            tracing_subscriber::registry().with(logs.clone()),
            || {
                // ① band 0 → drawn 18: one warning, signature recorded.
                bar.update(
                    snapshot(vec![band_display(Some(0))]),
                    BarPreferences::default(),
                    &mut surface,
                );
                assert_eq!(split_warns(&logs), 1);
                assert_eq!(bar.band_split.get(&1), Some(&(0, 18.0_f64.to_bits())));
                // ② the same signature is not re-sent.
                bar.update(
                    snapshot(vec![band_display(Some(0))]),
                    BarPreferences::default(),
                    &mut surface,
                );
                assert_eq!(
                    split_warns(&logs),
                    1,
                    "an unchanged signature is not resent"
                );
                // ③ a changed signature is.
                bar.update(
                    snapshot(vec![band_display(Some(12))]),
                    BarPreferences::default(),
                    &mut surface,
                );
                assert_eq!(split_warns(&logs), 2);
                assert_eq!(bar.band_split.get(&1), Some(&(12, 18.0_f64.to_bits())));
                // ④ a healed split adds no warning and removes the signature.
                bar.update(
                    snapshot(vec![band_display(Some(24))]),
                    BarPreferences::default(),
                    &mut surface,
                );
                assert_eq!(split_warns(&logs), 2, "a healed split adds no warning");
                assert!(
                    !bar.band_split.contains_key(&1),
                    "the healed signature must be removed"
                );
                // ⑤ the split is re-logged after healing.
                bar.update(
                    snapshot(vec![band_display(Some(12))]),
                    BarPreferences::default(),
                    &mut surface,
                );
                assert_eq!(split_warns(&logs), 3, "a healed split is re-logged");
                // ⑥ a fallback round clears the signature too.
                bar.update(
                    snapshot(vec![band_display(None)]),
                    BarPreferences::default(),
                    &mut surface,
                );
                assert!(
                    !bar.band_split.contains_key(&1),
                    "a fallback round clears the signature"
                );
                // ⑦ and the split is re-logged after that.
                bar.update(
                    snapshot(vec![band_display(Some(12))]),
                    BarPreferences::default(),
                    &mut surface,
                );
                assert_eq!(split_warns(&logs), 4);
                // ⑧ a vanished display is cleaned up with its state.
                bar.update(
                    snapshot(Vec::new()),
                    BarPreferences::default(),
                    &mut surface,
                );
                assert!(
                    !bar.band_split.contains_key(&1),
                    "a vanished display must not leak its signature"
                );
            },
        );
    }
}
