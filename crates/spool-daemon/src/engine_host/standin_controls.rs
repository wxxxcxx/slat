//! Stand-in controls inside Snapshot Proxy stand-ins.
//!
//! The engine owns every decision here: which controls exist, when the cluster
//! is visible, which button a press landed on, and whether the action may be
//! dispatched. The platform only draws and animates. No pointer path reads AX:
//! capabilities are probed at engine-loop boundaries and cached per window.

use super::EngineHost;
use spool_domain::{
    DiagnosticEvent, DiagnosticsReporting, DirtyReason, Point, ReadError, Rect, SpaceId,
    StandInControl, StandInControlAction, StandInControlCapabilities, StandInControlMenuAction,
    StandInControlMenuItem, StandInControlMenuLayout, StandInControlMenuPresentation,
    StandInControlMenuPresentationItem, StandInControlState, StandInControlsPresentation,
    StandInControlsPresentationSpec, Window, WindowControlState, WindowFactChange, WindowId,
    WindowWriteError, WindowWriting, contains_point, standin_control_cluster,
    standin_control_menu_layout,
};
use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

/// One control action may touch its window for this long before the next
/// reconcile may lay that window out again. Facts normally clear the grace much
/// earlier; the timeout is the "the app never answered" fallback. Native full
/// screen runs a longer animation and a Space transition, so it gets more room.
#[cfg(test)]
fn control_grace_timeout(_action: StandInControlAction) -> Duration {
    Duration::ZERO
}

#[cfg(not(test))]
fn control_grace_timeout(action: StandInControlAction) -> Duration {
    match action {
        StandInControlAction::Fullscreen => Duration::from_secs(4),
        StandInControlAction::Close | StandInControlAction::Minimize => {
            Duration::from_millis(1_500)
        }
    }
}

/// How long a control write gets to show up as a fact before the engine
/// presses the title-bar button from its loop.
///
/// The write is sub-millisecond; this is the fact's window, not the write's.
/// A minimize's `WindowMinimized` fact normally arrives well before this, and
/// the direct `control_state` read at the deadline is the second confirmation.
/// Full screen owns a Space transition, so its window is longer. Both are
/// shorter than their grace so the button result is known before the grace
/// expires.
#[cfg(test)]
fn control_fallback_delay(_action: StandInControlAction) -> Duration {
    // Tests pin the fallback explicitly so an unrelated engine tick never
    // presses a button behind their back.
    Duration::from_secs(3_600)
}

#[cfg(not(test))]
fn control_fallback_delay(action: StandInControlAction) -> Duration {
    match action {
        StandInControlAction::Minimize => Duration::from_millis(800),
        StandInControlAction::Fullscreen => Duration::from_secs(2),
        StandInControlAction::Close => Duration::from_secs(3_600),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct PressedControl {
    window: WindowId,
    control: StandInControl,
}

/// The engine-side confirmation of one control write and, when needed, its
/// bounded button fallback.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct ControlFallback {
    /// Whether the attribute write was accepted. A refused write presses the
    /// button without waiting for a fact.
    pub(super) write_accepted: bool,
    /// The first engine-loop tick at or after this instant may confirm and
    /// press.
    pub(super) at: Instant,
    /// The button fallback already ran; it runs at most once.
    pub(super) attempted: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct PendingControlAction {
    action: StandInControlAction,
    deadline: Instant,
    /// `None` for actions with no button fallback (close). Set right after the
    /// write so the fallback knows whether the write was accepted.
    fallback: Option<ControlFallback>,
}

/// How many Accessibility capability reads one reconcile boundary may take.
/// Reads never run on the pointer path, so a re-presented stand-in depends on
/// this budget to become drawable again. The stand-in under the pointer is not
/// queued behind the budget: it takes its read at the engine-loop boundary
/// before the snapshot-gated reconcile (see
/// [`EngineHost::refresh_hovered_standin_control_capabilities`]).
const MAX_CAPABILITY_READS_PER_RECONCILE: usize = 2;

/// The one open Control Menu. Its screen rect is the same rect the engine
/// hit-tests, so the platform can only draw it verbatim.
pub(super) struct OpenControlMenu {
    window: WindowId,
    items: Vec<StandInControlMenuItem>,
    layout: StandInControlMenuLayout,
    /// The row under the pointer. Rows are identified by their action, not
    /// their position, so a future second entry cannot confuse the two.
    hovered: Option<StandInControlMenuAction>,
}

/// Everything the engine remembers about stand-in controls.
pub(super) struct StandInControlsState {
    spec: StandInControlsPresentationSpec,
    hovered: Option<WindowId>,
    hovered_control: Option<StandInControl>,
    pressed: Option<PressedControl>,
    /// The last capability read per window. This is the drawable truth: an
    /// invalidation marks the entry stale instead of deleting it, so a
    /// re-presented stand-in can draw its real cluster while the confirming
    /// read is still pending.
    capabilities: BTreeMap<WindowId, StandInControlCapabilities>,
    /// Windows whose entry above must be confirmed at the next reconcile
    /// boundary (a window fact arrived, or the Space/display inventory
    /// changed). The last known value stays drawable until that read lands.
    stale_capabilities: BTreeSet<WindowId>,
    pending: BTreeMap<WindowId, PendingControlAction>,
    menu: Option<OpenControlMenu>,
    /// The green control the pointer has been resting on, and since when. The
    /// engine loop's boundary check turns this into an open menu; there is no
    /// extra timer.
    menu_hover_since: Option<(WindowId, Instant)>,
    menu_open_delay: Duration,
    pressed_menu_item: Option<StandInControlMenuAction>,
    /// Capability reads that failed, so each window is diagnosed once rather
    /// than on every reconcile.
    reported_read_failures: BTreeSet<WindowId>,
    /// Windows whose z-order inventory read failed, so the fail-open decision
    /// is diagnosed once per window rather than on every press.
    reported_z_order_failures: BTreeSet<WindowId>,
    /// Windows whose Space membership made the z-order guard fail open -- a
    /// candidate occluder's membership, or the pointer's Visible Space itself.
    /// Keyed by platform window number so each decision is diagnosed once
    /// rather than on every press.
    reported_z_order_space_failures: BTreeSet<WindowId>,
    reported_accessibility_denied: bool,
    /// Accessibility is refused, so no capability can be read and no control
    /// may be drawn.
    accessibility_denied: bool,
}

impl StandInControlsState {
    pub(super) fn new(spec: StandInControlsPresentationSpec) -> Self {
        Self {
            spec,
            hovered: None,
            hovered_control: None,
            pressed: None,
            capabilities: BTreeMap::new(),
            stale_capabilities: BTreeSet::new(),
            pending: BTreeMap::new(),
            menu: None,
            menu_hover_since: None,
            menu_open_delay: Duration::from_secs_f64(spec.menu_open_delay_seconds.max(0.0)),
            pressed_menu_item: None,
            reported_read_failures: BTreeSet::new(),
            reported_z_order_failures: BTreeSet::new(),
            reported_z_order_space_failures: BTreeSet::new(),
            reported_accessibility_denied: false,
            accessibility_denied: false,
        }
    }

    #[cfg(test)]
    pub(super) fn set_menu_open_delay(&mut self, delay: Duration) {
        self.menu_open_delay = delay;
    }

    pub(super) fn menu_is_open_for(&self, window: WindowId) -> bool {
        self.menu.as_ref().is_some_and(|menu| menu.window == window)
    }

    pub(super) fn enabled(&self) -> bool {
        self.spec.enabled
    }

    pub(super) fn pressed(&self) -> Option<PressedControl> {
        self.pressed
    }

    pub(super) fn pending(&self) -> &BTreeMap<WindowId, PendingControlAction> {
        &self.pending
    }

    pub(super) fn is_pending(&self, window: WindowId) -> bool {
        self.pending.contains_key(&window)
    }

    pub(super) fn capabilities(&self, window: WindowId) -> Option<StandInControlCapabilities> {
        self.capabilities.get(&window).copied()
    }

    /// Whether at least one capability read has landed for this window. Until
    /// then the cluster has no honest state to draw.
    fn knows_capabilities(&self, window: WindowId) -> bool {
        self.capabilities.contains_key(&window)
    }

    /// Keep the last known value drawable and have the next reconcile confirm
    /// it. Used where the window inventory moved but the windows themselves
    /// did not, so their Accessibility capabilities cannot have changed.
    fn mark_capabilities_stale(&mut self, window: WindowId) {
        if self.capabilities.contains_key(&window) {
            self.stale_capabilities.insert(window);
        }
    }
}

fn is_wired(control: StandInControl) -> bool {
    // Zoom is deliberately absent: only the three actions that take the window
    // out of layout are real affordances under Spool.
    matches!(
        control,
        StandInControl::Close | StandInControl::Minimize | StandInControl::Fullscreen
    )
}

/// The rows of one window's menu. A control that is absent from the window is
/// absent from the menu too; one that exists but is disabled keeps its row and
/// draws it greyed out, exactly like the button cluster.
fn menu_items(capabilities: StandInControlCapabilities) -> Vec<StandInControlMenuItem> {
    StandInControlMenuAction::ALL
        .into_iter()
        .filter(|action| {
            let control = action.control();
            is_wired(control) && capabilities.availability(control).available
        })
        .map(|action| StandInControlMenuItem {
            action,
            title: action.title(),
            enabled: capabilities.availability(action.control()).is_actionable(),
        })
        .collect()
}

/// Whether a drawn row may be chosen right now. Capabilities are re-read at
/// reconcile boundaries, so an already-open menu can lose an action.
fn menu_item_is_enabled(
    capabilities: Option<StandInControlCapabilities>,
    item: StandInControlMenuItem,
) -> bool {
    item.enabled
        && capabilities.is_some_and(|capabilities| {
            capabilities
                .availability(item.action.control())
                .is_actionable()
        })
}

impl<D, W, G> EngineHost<D, W, G>
where
    D: super::EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    #[cfg(test)]
    pub(super) fn controls_are_pending_for(&self, window: WindowId) -> bool {
        self.controls.is_pending(window)
    }

    /// Whether the pointer currently rests on a presented stand-in in the
    /// pointer's Visible Space. Hover itself is presentation-only, so this
    /// never diagnoses a Space refusal.
    ///
    /// While a Control Menu is open, the pointer counts as inside as long as it
    /// stays within the stand-in or the menu, so choosing a row does not fade
    /// the cluster out from under the user.
    pub(super) fn update_standin_control_hover(&mut self, point: Point) {
        if !self.controls.enabled() {
            return;
        }
        if self.pointer_is_on_open_menu(point) {
            return;
        }
        let Some(window) = self.standins.stand_in_at(point) else {
            self.hide_standin_controls();
            return;
        };
        if !self.stand_in_is_in_pointer_space_quiet(window, point) {
            self.hide_standin_controls();
            return;
        }
        if self.controls.menu_is_open_for(window) {
            if let Some(menu) = self.controls.menu.as_mut()
                && menu.hovered.take().is_some()
            {
                self.present_standin_control_menu(window);
            }
        } else if self.controls.menu.is_some() {
            // The pointer came back onto a different stand-in: the menu belongs
            // to the stand-in the pointer left, and only one may be open.
            self.close_standin_control_menu();
        }
        if self.controls.hovered != Some(window) {
            if let Some(previous) = self.controls.hovered.replace(window) {
                self.standins.set_controls_visible(previous, false);
                self.present_standin_controls(previous);
            }
            // Visibility belongs to `present_standin_controls`: it withholds
            // the cluster until the window's capabilities are known instead of
            // revealing a row of dead buttons.
            self.present_standin_controls(window);
            if !self.controls.knows_capabilities(window) {
                // Accessibility is never read on the pointer path. Ask the
                // next reconcile boundary to take the read that unblocks the
                // cluster.
                self.scheduler
                    .mark_dirty(DirtyReason::StandinCapabilityPending);
            }
        }
        let hovered_control = self.standin_control_at(point, window);
        if self.controls.hovered_control != hovered_control {
            self.controls.hovered_control = hovered_control;
            self.present_standin_controls(window);
        }
        // The green control's dwell timer. The engine loop turns it into an
        // open menu; leaving the green control cancels it.
        let on_green = hovered_control == Some(StandInControl::Fullscreen);
        let already_tracked = self
            .controls
            .menu_hover_since
            .is_some_and(|(tracked, _)| tracked == window);
        if on_green {
            if !already_tracked {
                self.controls.menu_hover_since = Some((window, Instant::now()));
            }
        } else {
            self.controls.menu_hover_since = None;
        }
    }

    /// The pointer is inside the open menu: keep the cluster visible, move the
    /// row highlight, and never let the menu anchor its own dwell timer.
    fn pointer_is_on_open_menu(&mut self, point: Point) -> bool {
        let Some(window) = self.controls.menu.as_ref().map(|menu| menu.window) else {
            return false;
        };
        let inside = self
            .controls
            .menu
            .as_ref()
            .is_some_and(|menu| menu.layout.rect.contains(point));
        if inside {
            let hovered = self.controls.menu.as_ref().and_then(|menu| {
                menu.layout
                    .item_at(point)
                    .and_then(|index| menu.items.get(index))
                    .map(|item| item.action)
            });
            let changed = self
                .controls
                .menu
                .as_ref()
                .is_some_and(|menu| menu.hovered != hovered);
            if changed {
                if let Some(menu) = self.controls.menu.as_mut() {
                    menu.hovered = hovered;
                }
                self.present_standin_control_menu(window);
            }
            self.controls.hovered_control = None;
            self.controls.menu_hover_since = None;
            return true;
        }
        let on_standin = self
            .standins
            .stand_in_rect(window)
            .is_some_and(|rect| rect.contains(point));
        if !on_standin {
            // Leaving the stand-in ∪ menu closes the menu and fades the
            // cluster; the click, if any, is ordinary desktop input.
            self.hide_standin_controls();
            return true;
        }
        false
    }

    /// The engine-loop boundary check that opens the menu after the pointer
    /// has rested on the green control for `menu_open_delay_seconds`. It rides
    /// the existing tick; there is no menu timer.
    pub(super) fn update_standin_control_menu(&mut self) {
        if !self.controls.enabled() || self.controls.menu.is_some() {
            return;
        }
        let Some((window, since)) = self.controls.menu_hover_since else {
            return;
        };
        if self.controls.hovered != Some(window)
            || self.controls.hovered_control != Some(StandInControl::Fullscreen)
        {
            self.controls.menu_hover_since = None;
            return;
        }
        if Instant::now() < since + self.controls.menu_open_delay {
            return;
        }
        self.open_standin_control_menu(window);
    }

    fn open_standin_control_menu(&mut self, window: WindowId) {
        let Some(rect) = self.standins.stand_in_rect(window) else {
            return;
        };
        let Some(capabilities) = self.controls.capabilities(window) else {
            return;
        };
        let Some(screen) = self.standin_screen_rect(rect) else {
            return;
        };
        let controls = self.drawn_control_list(window);
        let Some(cluster) = standin_control_cluster(rect, &controls, &self.controls.spec) else {
            return;
        };
        let items = menu_items(capabilities);
        let Some(layout) =
            standin_control_menu_layout(&cluster, items.len(), screen, &self.controls.spec)
        else {
            return;
        };
        self.controls.menu = Some(OpenControlMenu {
            window,
            items,
            layout,
            hovered: None,
        });
        self.controls.menu_hover_since = None;
        self.present_standin_control_menu(window);
    }

    /// The screen whose visible frame anchors the menu: the one under the
    /// stand-in, else the active display, else the first.
    fn standin_screen_rect(&self, standin: Rect) -> Option<Rect> {
        let center = Point::new(
            standin.origin.x + standin.size.width / 2.0,
            standin.origin.y + standin.size.height / 2.0,
        );
        let displays = self.desktop.displays().ok()?;
        displays
            .iter()
            .find(|display| display.frame.contains(center))
            .or_else(|| displays.iter().find(|display| display.is_active))
            .or_else(|| displays.first())
            .map(|display| display.visible_frame)
    }

    pub(super) fn close_standin_control_menu(&mut self) {
        if let Some(menu) = self.controls.menu.take() {
            self.standins.present_control_menu(menu.window, None);
        }
        self.controls.pressed_menu_item = None;
        self.controls.menu_hover_since = None;
    }

    pub(super) fn present_standin_control_menu(&mut self, window: WindowId) {
        let Some(menu) = self.controls.menu.as_ref() else {
            return;
        };
        if menu.window != window {
            return;
        }
        let capabilities = self.controls.capabilities(window);
        let pressed = self.controls.pressed_menu_item;
        let items = menu
            .items
            .iter()
            .map(|item| {
                let enabled = menu_item_is_enabled(capabilities, *item);
                StandInControlMenuPresentationItem {
                    title: item.title,
                    enabled,
                    hovered: menu.hovered == Some(item.action),
                    pressed: enabled && pressed == Some(item.action),
                }
            })
            .collect::<Vec<_>>();
        let presentation = StandInControlMenuPresentation {
            rect: menu.layout.rect,
            items,
        };
        self.standins
            .present_control_menu(window, Some(presentation));
    }

    fn menu_item_at(&self, point: Point) -> Option<(WindowId, StandInControlMenuAction)> {
        let menu = self.controls.menu.as_ref()?;
        let action = menu
            .layout
            .item_at(point)
            .and_then(|index| menu.items.get(index))
            .map(|item| item.action)?;
        Some((menu.window, action))
    }

    /// Drop the visible cluster without touching any window. Space switches,
    /// display changes, dismissal, Stage Manager pauses and daemon stop use
    /// this so a stale cluster is never left on screen.
    pub(super) fn hide_standin_controls(&mut self) {
        self.close_standin_control_menu();
        if let Some(window) = self.controls.hovered.take() {
            self.standins.set_controls_visible(window, false);
            self.present_standin_controls(window);
        }
        self.controls.hovered_control = None;
        self.controls.pressed = None;
    }

    /// Forget the visible per-window control state. Used when the Space or
    /// display inventory changed. The capability entries stay drawable: the
    /// windows themselves did not change, and a re-presented stand-in must not
    /// flash a dead cluster while the confirming read is pending. Every entry
    /// is marked stale so the next reconcile re-confirms it.
    pub(super) fn clear_standin_controls(&mut self) {
        self.hide_standin_controls();
        for window in self
            .controls
            .capabilities
            .keys()
            .copied()
            .collect::<Vec<_>>()
        {
            self.controls.mark_capabilities_stale(window);
        }
        self.controls.reported_read_failures.clear();
        self.controls.reported_z_order_failures.clear();
        self.controls.reported_z_order_space_failures.clear();
        self.controls.accessibility_denied = false;
    }

    /// Tiling-off and every other "stand-ins are gone" reset: forget the grace
    /// periods and the capability entries too, because no cover will consume
    /// them any more.
    pub(super) fn reset_standin_controls(&mut self) {
        self.clear_standin_controls();
        self.controls.capabilities.clear();
        self.controls.stale_capabilities.clear();
        self.controls.pending.clear();
        self.sync_control_grace();
    }

    /// Record a MouseDown that landed on a visible, enabled control. Returns
    /// true when the press belongs to the cluster, in which case the caller
    /// must not fall through to the ordinary stand-in focus path.
    ///
    /// Menu rows are checked first; a click elsewhere while the menu is open
    /// closes it and continues down the ordinary path, exactly as a native
    /// menu dismisses and lets the click through.
    pub(super) fn begin_standin_control_press(&mut self, point: Point) -> bool {
        if !self.controls.enabled() {
            return false;
        }
        if self.begin_standin_menu_press(point) {
            return true;
        }
        // Any click outside the menu dismisses it, even when it also lands on
        // a button; the click itself is not swallowed by the dismissal.
        if self.controls.menu.is_some() {
            self.close_standin_control_menu();
        }
        self.begin_standin_button_press(point)
    }

    fn begin_standin_button_press(&mut self, point: Point) -> bool {
        let Some(window) = self.controls.hovered else {
            return false;
        };
        if self.standins.stand_in_at(point) != Some(window) {
            return false;
        }
        if self.controls.is_pending(window) {
            return false;
        }
        let Some(control) = self.standin_control_at(point, window) else {
            return false;
        };
        self.controls.pressed = Some(PressedControl { window, control });
        self.controls.hovered_control = Some(control);
        self.present_standin_controls(window);
        true
    }

    fn begin_standin_menu_press(&mut self, point: Point) -> bool {
        let Some((window, action)) = self.menu_item_at(point) else {
            return false;
        };
        self.controls.pressed_menu_item = Some(action);
        self.present_standin_control_menu(window);
        true
    }

    /// Mouse motion while a control is held. Leaving the hit rect cancels the
    /// press, exactly like a native button. Returns whether a press was active
    /// so the caller can skip other pointer work.
    pub(super) fn update_standin_control_drag(&mut self, point: Point) -> bool {
        if let Some(pressed_action) = self.controls.pressed_menu_item {
            let still_inside =
                self.menu_item_at(point).map(|(_, action)| action) == Some(pressed_action);
            if !still_inside {
                self.controls.pressed_menu_item = None;
                if let Some(window) = self.controls.menu.as_ref().map(|menu| menu.window) {
                    self.present_standin_control_menu(window);
                }
            }
            return true;
        }
        let Some(pressed) = self.controls.pressed else {
            return false;
        };
        if self.controls.hovered != Some(pressed.window) {
            return false;
        }
        let still_inside = self.standin_control_at(point, pressed.window) == Some(pressed.control);
        if !still_inside {
            self.controls.pressed = None;
            self.present_standin_controls(pressed.window);
        }
        true
    }

    /// MouseUp on a menu row. The action dispatches only when the release is
    /// still on the same enabled row.
    fn finish_standin_menu_press(&mut self, point: Point) -> bool {
        let Some(menu_window) = self.controls.menu.as_ref().map(|menu| menu.window) else {
            self.controls.pressed_menu_item = None;
            return false;
        };
        let Some(pressed_action) = self.controls.pressed_menu_item.take() else {
            return false;
        };
        self.present_standin_control_menu(menu_window);
        if self.menu_item_at(point) != Some((menu_window, pressed_action)) {
            return true;
        }
        let Some(item) = self
            .controls
            .menu
            .as_ref()
            .and_then(|menu| menu.items.iter().find(|item| item.action == pressed_action))
            .copied()
        else {
            return true;
        };
        if !menu_item_is_enabled(self.controls.capabilities(menu_window), item) {
            return true;
        }
        // Same Visible Space rule as a button press: a stand-in the pointer is
        // not really looking at cannot steal the action. The refusal path is
        // the existing activation refusal, so the diagnostic category and
        // wording stay shared.
        if !self.standin_control_space_allows(menu_window, point) {
            return true;
        }
        self.dispatch_standin_control(menu_window, item.action.control());
        true
    }

    /// The activation Space rule applied to a control action. Reads the display
    /// inventory (never Accessibility) and reports the existing activation
    /// refusal when the stand-in is outside the pointer's Visible Space.
    fn standin_control_space_allows(&mut self, window: WindowId, point: Point) -> bool {
        let Ok(displays) = self.desktop.displays() else {
            return false;
        };
        self.stand_in_is_in_pointer_space(window, point, &displays)
    }

    /// MouseUp on a control. Dispatch only when the pointer is still on the
    /// same hit rect and the stand-in is really the topmost WindowServer
    /// window under the pointer.
    pub(super) fn finish_standin_control_press(&mut self, point: Point) -> bool {
        if self.finish_standin_menu_press(point) {
            return true;
        }
        let Some(pressed) = self.controls.pressed.take() else {
            return false;
        };
        self.present_standin_controls(pressed.window);
        let same = self.standins.stand_in_at(point) == Some(pressed.window)
            && self.standin_control_at(point, pressed.window) == Some(pressed.control);
        if !same {
            return true;
        }
        if !self.standin_control_z_order_ok(pressed.window, point) {
            self.report_control_action(
                spool_domain::DiagnosticLevel::Notice,
                pressed.window,
                pressed.control,
                "dispatch",
                "refused",
                "the stand-in is not the topmost window under the pointer",
            );
            return true;
        }
        if !self.standin_control_space_allows(pressed.window, point) {
            return true;
        }
        self.dispatch_standin_control(pressed.window, pressed.control);
        true
    }

    /// The control under `point` that the engine would act on: present,
    /// enabled, and wired. Disabled and missing controls never intercept.
    fn standin_control_at(&self, point: Point, window: WindowId) -> Option<StandInControl> {
        let rect = self.standins.stand_in_rect(window)?;
        let controls = self.drawn_control_list(window);
        let layout = standin_control_cluster(rect, &controls, &self.controls.spec)?;
        let capabilities = self.controls.capabilities(window);
        layout.hit_rects.iter().find_map(|(control, hit)| {
            (hit.contains(point)
                && self.control_is_actionable(capabilities, *control)
                && is_wired(*control))
            .then_some(*control)
        })
    }

    fn control_is_actionable(
        &self,
        capabilities: Option<StandInControlCapabilities>,
        control: StandInControl,
    ) -> bool {
        capabilities.is_some_and(|capabilities| capabilities.availability(control).is_actionable())
    }

    fn drawn_control_list(&self, window: WindowId) -> Vec<StandInControl> {
        if self.controls.accessibility_denied {
            return Vec::new();
        }
        let capabilities = self.controls.capabilities(window);
        StandInControl::ALL
            .into_iter()
            .filter(|control| {
                capabilities
                    .map(|capabilities| capabilities.availability(*control).available)
                    // No read has landed for this window. The cluster is
                    // withheld until one does, so this only keeps the button
                    // geometry complete for a caller that asks anyway.
                    .unwrap_or(true)
            })
            .collect()
    }

    fn controls_presentation(&self, window: WindowId) -> StandInControlsPresentation {
        let capabilities = self.controls.capabilities(window);
        let controls = self
            .drawn_control_list(window)
            .into_iter()
            .map(|control| StandInControlState {
                control,
                enabled: self.control_is_actionable(capabilities, control) && is_wired(control),
            })
            .collect();
        StandInControlsPresentation {
            controls,
            hovered: (self.controls.hovered == Some(window))
                .then_some(self.controls.hovered_control)
                .flatten(),
            pressed: self
                .controls
                .pressed
                .filter(|pressed| pressed.window == window)
                .map(|pressed| pressed.control),
        }
    }

    pub(super) fn present_standin_controls(&mut self, window: WindowId) {
        if !self.controls.enabled() {
            return;
        }
        let visible =
            self.controls.hovered == Some(window) || self.controls.menu_is_open_for(window);
        if visible
            && !self.controls.knows_capabilities(window)
            && !self.controls.accessibility_denied
        {
            // No capability read has landed for this window. Drawing now would
            // paint every button disabled until the read completes, so the
            // cluster stays hidden and the read reveals it live.
            self.standins.set_controls_visible(window, false);
            return;
        }
        let presentation = self.controls_presentation(window);
        self.standins.set_controls_visible(window, visible);
        self.standins.present_controls(window, presentation);
    }

    /// Whether the WindowServer would hand a press at `point` to the stand-in.
    ///
    /// The decision is read from the WindowServer window order and bounds only.
    /// Reading it from the AX snapshot generation instead made it depend on a
    /// fact that is invalidated by exactly the window writes and Space events
    /// that precede a press, so "unreadable" was reported as "not topmost" and
    /// every control click was refused.
    ///
    /// A stand-in is masked only by a window that can own the press from a
    /// higher layer (or from the same layer, in front of it): another
    /// application's window, or another presented stand-in, **on the same
    /// Visible Space**. The on-screen list is not Space-scoped, so a window
    /// that does not cover the pointer, or that lives on another Space, is
    /// never a blocker however early it appears in the list. See
    /// [`window_can_own_a_press`] for why Spool's click-through overlays never
    /// count and [`window_is_above_target`] for the ordering rule.
    fn standin_control_z_order_ok(&mut self, window: WindowId, point: Point) -> bool {
        let Some(platform_window) = self.standins.standin_window_number(window) else {
            return false;
        };
        let windows = match self.desktop.window_hit_test_order() {
            Ok(windows) => {
                self.controls.reported_z_order_failures.remove(&window);
                windows
            }
            Err(error) => {
                // "Could not read" is not "not topmost". The press already
                // reached this stand-in through Spool's own hover and Space
                // facts, and refusing here would make a transient WindowServer
                // read failure look like another window covering the stand-in --
                // the defect this guard is here to avoid repeating. The action
                // still lands on the window the stand-in represents, so the
                // residual risk is a click the user aimed at a covering window.
                if self.controls.reported_z_order_failures.insert(window) {
                    let mut fields = BTreeMap::new();
                    fields.insert("window".into(), window.0.to_string());
                    fields.insert("reason".into(), error.to_string());
                    self.desktop_diagnostics.report(DiagnosticEvent::new(
                        spool_domain::DiagnosticLevel::Notice,
                        "stand-in control z-order unreadable",
                        fields,
                        BTreeMap::new(),
                    ));
                }
                return true;
            }
        };
        let Some(target_index) = windows
            .iter()
            .position(|candidate| candidate.id == platform_window && candidate.is_on_screen)
        else {
            // A readable inventory without the stand-in is evidence that the
            // WindowServer does not have it on screen at all, so it cannot own
            // the press.
            return false;
        };
        let target = &windows[target_index];
        let stand_ins = self
            .standins
            .presented_standins()
            .into_iter()
            .map(|(_, platform_window)| platform_window)
            .collect::<BTreeSet<_>>();
        // The on-screen list is not Space-scoped: it also holds windows that
        // belong to other Spaces at their own stacking positions. A window can
        // take this press only when it is on the same Visible Space the user is
        // looking at, so a window they cannot see never refuses a control they
        // pressed on the stand-in.
        let Some(visible_space) = self.z_order_visible_space(point) else {
            // "Could not read" is not "covered", exactly like the order read
            // above: fail open and diagnose once per window.
            self.report_z_order_space_unreadable(
                platform_window,
                "the pointer's Visible Space is unreadable",
            );
            return true;
        };
        // The Space resolved: a later failure of the same window's read is a
        // new fact worth diagnosing.
        self.controls
            .reported_z_order_space_failures
            .remove(&platform_window);
        // A candidate that left the list cannot be asked about again; forget
        // its diagnosis so the set stays bounded by the live inventory.
        self.controls
            .reported_z_order_space_failures
            .retain(|candidate| windows.iter().any(|entry| entry.id == *candidate));
        let masked = windows.iter().enumerate().any(|(index, candidate)| {
            candidate.id != platform_window
                && window_can_own_a_press(candidate, point, target, &stand_ins)
                && window_is_above_target(candidate, index, target, target_index)
                && self.window_masks_in_visible_space(candidate.id, visible_space)
        });
        !masked
    }

    /// The Space the pointer -- and therefore the pressed stand-in -- is being
    /// looked at in: the pointer display's current Space, with the system
    /// active Space as the fallback, the same rule activation uses.
    fn z_order_visible_space(&self, point: Point) -> Option<SpaceId> {
        let displays = self.desktop.displays().unwrap_or_default();
        self.visible_space_under_pointer(point, &displays)
    }

    /// Whether a candidate window can take the press on the Visible Space.
    ///
    /// Reads the candidate's live Space membership. Membership that cannot be
    /// read is never evidence that the window covers the pointer -- refusing on
    /// it would repeat the "unreadable is not covered" defect -- so the
    /// candidate fails open and the decision is diagnosed once per window.
    fn window_masks_in_visible_space(
        &mut self,
        candidate: WindowId,
        visible_space: SpaceId,
    ) -> bool {
        match self.desktop.spaces_of_window(candidate) {
            Ok(Some(spaces)) if !spaces.is_empty() => {
                self.controls
                    .reported_z_order_space_failures
                    .remove(&candidate);
                spaces.contains(&visible_space)
            }
            Ok(_) => {
                self.report_z_order_space_unreadable(
                    candidate,
                    "the desktop read returned no Space",
                );
                false
            }
            Err(error) => {
                self.report_z_order_space_unreadable(candidate, &error.to_string());
                false
            }
        }
    }

    fn report_z_order_space_unreadable(&mut self, candidate: WindowId, reason: &str) {
        if self
            .controls
            .reported_z_order_space_failures
            .insert(candidate)
        {
            let mut fields = BTreeMap::new();
            fields.insert("window".into(), candidate.0.to_string());
            fields.insert("reason".into(), reason.into());
            self.desktop_diagnostics.report(DiagnosticEvent::new(
                spool_domain::DiagnosticLevel::Notice,
                "stand-in control z-order Space unreadable",
                fields,
                BTreeMap::new(),
            ));
        }
    }

    /// Read capabilities for presented stand-ins that have none yet, at most
    /// two per reconcile. This is the only place the AX capability read runs.
    pub(super) fn refresh_standin_control_capabilities(&mut self) {
        if !self.controls.enabled() {
            return;
        }
        let presented = self.standins.presented_windows();
        let presented_set = presented.iter().copied().collect::<BTreeSet<_>>();
        if self
            .controls
            .hovered
            .is_some_and(|window| !presented_set.contains(&window))
        {
            self.hide_standin_controls();
        }
        if self
            .controls
            .menu
            .as_ref()
            .is_some_and(|menu| !presented_set.contains(&menu.window))
        {
            self.close_standin_control_menu();
        }
        if self
            .controls
            .menu_hover_since
            .is_some_and(|(window, _)| !presented_set.contains(&window))
        {
            self.controls.menu_hover_since = None;
        }
        self.controls
            .capabilities
            .retain(|window, _| presented_set.contains(window));
        self.controls
            .stale_capabilities
            .retain(|window| presented_set.contains(window));
        let stale_pending = self
            .controls
            .pending
            .keys()
            .copied()
            .filter(|window| !presented_set.contains(window))
            .collect::<Vec<_>>();
        for window in stale_pending {
            self.controls.pending.remove(&window);
        }
        self.sync_control_grace();
        self.controls
            .reported_read_failures
            .retain(|window| presented_set.contains(window));
        self.controls
            .reported_z_order_failures
            .retain(|window| presented_set.contains(window));
        let mut reads = 0;
        let mut deferred_unread = false;
        for window in presented {
            let known = self.controls.capabilities.contains_key(&window);
            let stale = self.controls.stale_capabilities.contains(&window);
            if known && !stale {
                continue;
            }
            if reads >= MAX_CAPABILITY_READS_PER_RECONCILE {
                // A window that has never been read is not merely stale: its
                // cluster is withheld until the read lands, so ask the next
                // reconcile to continue the backlog. A window whose read keeps
                // failing is left for the next fact instead of looping.
                deferred_unread |=
                    !known && !self.controls.reported_read_failures.contains(&window);
                continue;
            }
            reads += 1;
            self.read_standin_control_capabilities(window);
        }
        if deferred_unread && !self.controls.accessibility_denied {
            self.scheduler
                .mark_dirty(DirtyReason::StandinCapabilityPending);
        }
    }

    /// Take the one capability read a hover reveal is waiting on, at the
    /// engine-loop boundary.
    ///
    /// The reconcile pass that normally takes this read is gated on a fresh AX
    /// window snapshot generation and spends its budget on at most two
    /// stand-ins per pass. A hover reveals nothing until its window's
    /// capabilities are known, so routing the first read only through a
    /// snapshot-gated reconcile makes the cluster wait for a full capture of
    /// every application -- the delay that shows up as a cluster fading in a
    /// second late. The read is a direct per-window Accessibility query that
    /// needs no snapshot generation, so the hovered window takes it here, one
    /// window per loop boundary, and the reveal lands in the same iteration.
    /// Still not on the pointer path: the pointer only records the hover.
    pub(super) fn refresh_hovered_standin_control_capabilities(&mut self) {
        if !self.controls.enabled() || self.controls.accessibility_denied {
            return;
        }
        let Some(window) = self.controls.hovered else {
            return;
        };
        if self.controls.knows_capabilities(window) {
            return;
        }
        // A stand-in that left the screen between the pointer event and this
        // boundary has nothing to draw, and its capabilities would be dropped
        // by the next refresh anyway.
        if !self.standins.presented_windows().contains(&window) {
            return;
        }
        self.read_standin_control_capabilities(window);
    }

    /// Read one window's control capabilities and apply the result: store them
    /// and re-present the cluster and menu, or forget what was read when the
    /// window is no longer readable.
    fn read_standin_control_capabilities(&mut self, window: WindowId) {
        match self.desktop.control_capabilities(window) {
            Ok(Some(capabilities)) => {
                self.controls.capabilities.insert(window, capabilities);
                self.controls.stale_capabilities.remove(&window);
                // The full-screen fact is the confirmation a dispatched
                // fullscreen action waits for. This is the only place the
                // engine reads it, and it is a reconcile-boundary read.
                if capabilities.is_full_screen
                    && self
                        .controls
                        .pending
                        .get(&window)
                        .is_some_and(|pending| pending.action == StandInControlAction::Fullscreen)
                {
                    self.clear_control_grace(window);
                }
                self.present_standin_controls(window);
                if self.controls.menu_is_open_for(window) {
                    // A control that vanished from the window must vanish
                    // from an open menu too; a merely disabled one keeps
                    // its greyed row.
                    if capabilities
                        .availability(StandInControl::Fullscreen)
                        .available
                    {
                        self.present_standin_control_menu(window);
                    } else {
                        self.close_standin_control_menu();
                    }
                }
            }
            Ok(None) => {
                // The window is no longer readable, so what was read for
                // it is not evidence about anything on screen. Forget it
                // rather than drawing a stale cluster; a later successful
                // read (or the window's disappearance) decides the rest.
                self.controls.capabilities.remove(&window);
                self.controls.stale_capabilities.remove(&window);
            }
            Err(error @ ReadError::AccessibilityDenied) => {
                // Without Accessibility no control can be honoured, so the
                // cluster is hidden (not drawn dead) and the refusal is
                // diagnosed once in the desktop category.
                self.controls.accessibility_denied = true;
                self.hide_standin_controls();
                if !self.controls.reported_accessibility_denied {
                    self.controls.reported_accessibility_denied = true;
                    let mut fields = BTreeMap::new();
                    fields.insert("reason".into(), error.to_string());
                    self.desktop_diagnostics.report(DiagnosticEvent::new(
                        spool_domain::DiagnosticLevel::Error,
                        "stand-in control capabilities unavailable",
                        fields,
                        BTreeMap::new(),
                    ));
                }
            }
            Err(error) => {
                if self.controls.reported_read_failures.insert(window) {
                    let mut fields = BTreeMap::new();
                    fields.insert("window".into(), window.0.to_string());
                    fields.insert("reason".into(), error.to_string());
                    self.desktop_diagnostics.report(DiagnosticEvent::new(
                        spool_domain::DiagnosticLevel::Info,
                        "stand-in control capabilities unreadable",
                        fields,
                        BTreeMap::new(),
                    ));
                }
            }
        }
    }

    /// A window fact arrived. Its Accessibility capabilities may have changed,
    /// so the last known entry is marked stale and confirmed at the next
    /// reconcile boundary; the cluster keeps drawing the last known state
    /// meanwhile. A vanished window's entry is forgotten because that window
    /// identity ended.
    pub(super) fn on_standin_control_window_fact(&mut self, change: WindowFactChange) {
        let window = change.window_id();
        if matches!(change, WindowFactChange::Vanished(_)) {
            self.controls.capabilities.remove(&window);
            self.controls.stale_capabilities.remove(&window);
        } else {
            self.controls.mark_capabilities_stale(window);
        }
        if self.controls.hovered == Some(window) && matches!(change, WindowFactChange::Vanished(_))
        {
            self.hide_standin_controls();
        }
        let Some(pending) = self.controls.pending.get(&window).copied() else {
            return;
        };
        let confirmed = match pending.action {
            StandInControlAction::Close => matches!(change, WindowFactChange::Vanished(_)),
            StandInControlAction::Minimize => matches!(
                change,
                WindowFactChange::Minimized(_) | WindowFactChange::Restored(_)
            ),
            StandInControlAction::Fullscreen => false,
        };
        if confirmed {
            self.clear_control_grace(window);
        }
    }

    /// Pin the grace deadline of a pending action so a test can hold the grace
    /// period across an engine loop without changing the production timeout.
    #[cfg(test)]
    pub(super) fn set_standin_control_grace_deadline(
        &mut self,
        window: WindowId,
        deadline: Instant,
    ) {
        if let Some(pending) = self.controls.pending.get_mut(&window) {
            pending.deadline = deadline;
        }
    }

    /// Pin the fallback deadline of a pending action so a test can reach the
    /// engine-side confirmation without waiting the production delay.
    #[cfg(test)]
    pub(super) fn set_standin_control_fallback_deadline(&mut self, window: WindowId, at: Instant) {
        if let Some(fallback) = self
            .controls
            .pending
            .get_mut(&window)
            .and_then(|pending| pending.fallback.as_mut())
        {
            fallback.at = at;
        }
    }

    /// Confirm writes whose fact has not arrived yet, and press the title-bar
    /// button once when it is still missing.
    ///
    /// This is the asynchronous half of a control action: it runs on the
    /// engine loop, never on the pointer path, so a slow Dock animation or a
    /// stalled button cannot freeze input. The confirming window fact normally
    /// clears the pending first; this is the bounded second look. A refused
    /// write has nothing to confirm and presses on its next tick.
    pub(super) fn confirm_pending_control_actions(&mut self) {
        let now = Instant::now();
        let due = self
            .controls
            .pending
            .iter()
            .filter_map(|(window, pending)| {
                let fallback = pending.fallback?;
                (!fallback.attempted && now >= fallback.at).then_some((
                    *window,
                    pending.action,
                    fallback,
                ))
            })
            .collect::<Vec<_>>();
        for (window, action, fallback) in due {
            let control = action.control();
            if fallback.write_accepted {
                match self.desktop.control_state(window) {
                    Ok(Some(state)) if control_is_settled(action, state) => {
                        // The end state is already there even though its event
                        // did not reach the engine; nothing left to confirm.
                        self.clear_control_grace(window);
                        continue;
                    }
                    Ok(_) => self.report_control_action(
                        spool_domain::DiagnosticLevel::Notice,
                        window,
                        control,
                        "write",
                        "unconfirmed",
                        "no matching window fact arrived inside the fallback window",
                    ),
                    Err(error) => self.report_control_action(
                        spool_domain::DiagnosticLevel::Notice,
                        window,
                        control,
                        "write",
                        "unreadable",
                        &error.to_string(),
                    ),
                }
            }
            let result = match action {
                StandInControlAction::Minimize => self.writer.press_minimize_button(window),
                StandInControlAction::Fullscreen => self.writer.press_fullscreen_button(window),
                StandInControlAction::Close => unreachable!("close has no button fallback"),
            };
            match result {
                Ok(()) => self.report_control_action(
                    spool_domain::DiagnosticLevel::Notice,
                    window,
                    control,
                    "press",
                    "sent",
                    "",
                ),
                Err(error) => self.report_control_write_error(window, control, "press", &error),
            }
            if let Some(fallback) = self
                .controls
                .pending
                .get_mut(&window)
                .and_then(|pending| pending.fallback.as_mut())
            {
                fallback.attempted = true;
            }
        }
    }

    /// Expire grace periods that no fact confirmed. Called once per engine
    /// loop; this is not an extra timer, it rides the existing tick.
    pub(super) fn expire_standin_control_actions(&mut self) {
        let now = Instant::now();
        let expired = self
            .controls
            .pending
            .iter()
            .filter(|(_, pending)| now >= pending.deadline)
            .map(|(window, pending)| (*window, pending.action))
            .collect::<Vec<_>>();
        let expired_any = !expired.is_empty();
        for (window, action) in expired {
            self.controls.pending.remove(&window);
            let level = match action {
                StandInControlAction::Fullscreen => spool_domain::DiagnosticLevel::Error,
                StandInControlAction::Close | StandInControlAction::Minimize => {
                    spool_domain::DiagnosticLevel::Notice
                }
            };
            self.report_control_action(
                level,
                window,
                action.control(),
                "grace-expired",
                "timeout",
                "no matching window fact arrived",
            );
        }
        if expired_any {
            self.sync_control_grace();
            self.scheduler.mark_dirty(DirtyReason::ControlActionGrace);
        }
    }

    /// The second fullscreen confirmation: a Space change after the window has
    /// left the layout means the move into its FullscreenApp Space landed.
    pub(super) fn confirm_fullscreen_grace_after_space_change(&mut self) {
        let layout = self.engine.tiling_window_ids();
        let confirmed = self
            .controls
            .pending
            .iter()
            .filter(|(window, pending)| {
                pending.action == StandInControlAction::Fullscreen && !layout.contains(window)
            })
            .map(|(window, _)| *window)
            .collect::<Vec<_>>();
        for window in confirmed {
            self.clear_control_grace(window);
        }
    }

    fn clear_control_grace(&mut self, window: WindowId) {
        if self.controls.pending.remove(&window).is_some() {
            self.sync_control_grace();
            self.scheduler.mark_dirty(DirtyReason::ControlActionGrace);
        }
    }

    /// Publish the grace set to the stand-in host so it stops ordering the
    /// cover in front of the real window that reveal just raised.
    pub(super) fn sync_control_grace(&mut self) {
        let windows = self
            .controls
            .pending
            .keys()
            .copied()
            .collect::<BTreeSet<_>>();
        self.standins.set_control_grace(&windows);
    }

    /// A reveal write from the grace path itself must bypass the suppression
    /// wrapper; this is the low-level writer call.
    fn dispatch_standin_control(&mut self, window: WindowId, control: StandInControl) {
        let Some(capabilities) = self.controls.capabilities(window) else {
            return;
        };
        if !capabilities.availability(control).is_actionable() {
            return;
        }
        let action = match control {
            StandInControl::Close => StandInControlAction::Close,
            StandInControl::Minimize => StandInControlAction::Minimize,
            StandInControl::Fullscreen => StandInControlAction::Fullscreen,
        };
        self.controls.pending.insert(
            window,
            PendingControlAction {
                action,
                deadline: Instant::now() + control_grace_timeout(action),
                // Set by the dispatch below, once the write outcome is known.
                fallback: None,
            },
        );
        self.sync_control_grace();
        self.hide_standin_controls();
        self.report_control_action(
            spool_domain::DiagnosticLevel::Notice,
            window,
            control,
            "dispatch",
            "sent",
            "",
        );

        // Minimizing has no sheet or animation to show, so it is the one
        // action that deliberately leaves the window parked.
        if control == StandInControl::Minimize {
            self.dispatch_minimize(window);
            return;
        }

        // Reveal-first: put the real window where the user is looking and
        // raise it before pressing. The write goes straight to the low-level
        // writer because the grace wrapper would otherwise drop it.
        if let Some(rect) = self.standins.stand_in_rect(window) {
            // An application may clamp the write up to its minimum size. A
            // known capture size lets the reveal start centred on the stand-in
            // instead of overflowing only to the right and bottom.
            let target = self
                .standins
                .standin_snapshot_target(window)
                .map(|target| centered_reveal(rect, target.best_capture_size))
                .unwrap_or(rect);
            if let Err(error) = self.writer.place_interactive(window, target) {
                self.report_control_write_error(window, control, "reveal", &error);
            }
        }
        if let Err(error) = self.writer.activate(window) {
            self.report_control_write_error(window, control, "activate", &error);
        }
        match control {
            StandInControl::Close => match self.writer.close(window) {
                Ok(()) => self.report_control_press(window, control),
                Err(error) => self.report_control_write_error(window, control, "press", &error),
            },
            // The application owns the animation into its FullscreenApp Space.
            // The stand-in stays presented until a fact confirms the move, so
            // the cover never disappears before the real window is visible.
            // The write only issues the request; the confirmation and the
            // bounded button fallback ride later engine-loop ticks.
            StandInControl::Fullscreen => match self.writer.enter_fullscreen(window) {
                Ok(()) => {
                    self.schedule_control_fallback(window, true);
                    self.report_control_action(
                        spool_domain::DiagnosticLevel::Notice,
                        window,
                        control,
                        "write",
                        "sent",
                        "",
                    );
                }
                Err(error) => {
                    self.schedule_control_fallback(window, false);
                    self.report_control_write_error(window, control, "write", &error);
                }
            },
            StandInControl::Minimize => unreachable!("minimize is dispatched above"),
        }
    }

    /// Minimize the real window without revealing it.
    ///
    /// This only issues the `AXMinimized` write and returns. The write is
    /// sub-millisecond; the Dock animation and its fact are confirmed on a
    /// later engine loop, which is also where the title-bar button is pressed
    /// if the fact never arrives. The window is never activated: activation is
    /// not part of minimizing and AXRaise/AXMain on a minimized window is what
    /// used to restore it again.
    fn dispatch_minimize(&mut self, window: WindowId) {
        let control = StandInControl::Minimize;
        match self.writer.minimize(window) {
            Ok(()) => {
                self.schedule_control_fallback(window, true);
                self.report_control_action(
                    spool_domain::DiagnosticLevel::Notice,
                    window,
                    control,
                    "write",
                    "sent",
                    "",
                );
            }
            Err(error) => {
                // A refused write is still worth the bounded button fallback,
                // but the refusal itself is reported so the two stages stay
                // distinguishable.
                self.schedule_control_fallback(window, false);
                self.report_control_write_error(window, control, "write", &error);
            }
        }
    }

    /// Arm the engine-side confirmation for a pending control action.
    ///
    /// `write_accepted` decides whether the engine waits for the fact before
    /// pressing. A refused write has nothing to wait for, so its fallback is
    /// due on the next tick.
    fn schedule_control_fallback(&mut self, window: WindowId, write_accepted: bool) {
        let Some(pending) = self.controls.pending.get_mut(&window) else {
            return;
        };
        if pending.action == StandInControlAction::Close {
            return;
        }
        let delay = if write_accepted {
            control_fallback_delay(pending.action)
        } else {
            Duration::ZERO
        };
        pending.fallback = Some(ControlFallback {
            write_accepted,
            at: Instant::now() + delay,
            attempted: false,
        });
    }

    fn report_control_press(&self, window: WindowId, control: StandInControl) {
        self.report_control_action(
            spool_domain::DiagnosticLevel::Notice,
            window,
            control,
            "press",
            "sent",
            "",
        );
    }

    fn report_control_write_error(
        &self,
        window: WindowId,
        control: StandInControl,
        action: &str,
        error: &WindowWriteError,
    ) {
        let mut fields = BTreeMap::new();
        fields.insert("window".into(), window.0.to_string());
        fields.insert("control".into(), control.as_str().into());
        fields.insert("action".into(), action.into());
        fields.insert("outcome".into(), "failed".into());
        fields.insert("reason".into(), error.to_string());
        self.desktop_diagnostics.report(DiagnosticEvent::new(
            spool_domain::DiagnosticLevel::Error,
            "stand-in control write failed",
            fields,
            BTreeMap::new(),
        ));
    }

    fn report_control_action(
        &self,
        level: spool_domain::DiagnosticLevel,
        window: WindowId,
        control: StandInControl,
        action: &str,
        outcome: &str,
        reason: &str,
    ) {
        let mut fields = BTreeMap::new();
        fields.insert("window".into(), window.0.to_string());
        fields.insert("control".into(), control.as_str().into());
        fields.insert("action".into(), action.into());
        fields.insert("outcome".into(), outcome.into());
        if !reason.is_empty() {
            fields.insert("reason".into(), reason.into());
        }
        self.diagnostics.report(DiagnosticEvent::new(
            level,
            "standin control action",
            fields,
            BTreeMap::new(),
        ));
    }
}

/// Whether one control action's target fact is already true.
///
/// This is the engine-side confirmation: the window fact stream is the first
/// source, and a direct [`spool_domain::WindowReading::control_state`] read at
/// the fallback deadline is the second. Close has no button fallback, so it
/// never reaches here.
fn control_is_settled(action: StandInControlAction, state: WindowControlState) -> bool {
    match action {
        StandInControlAction::Minimize => state.is_minimized,
        StandInControlAction::Fullscreen => state.is_full_screen,
        StandInControlAction::Close => false,
    }
}

/// A reveal frame of `size` centred on the stand-in, so an application that
/// clamps to a larger minimum still starts its animation from the middle of
/// what the user is looking at.
fn centered_reveal(standin: spool_domain::Rect, size: spool_domain::Size) -> spool_domain::Rect {
    spool_domain::Rect::new(
        standin.origin.x + (standin.size.width - size.width) / 2.0,
        standin.origin.y + (standin.size.height - size.height) / 2.0,
        size.width,
        size.height,
    )
}

/// Writer wrapper that drops layout writes for windows under a control action
/// grace period. Every other window keeps its normal settled/interactive path.
pub(super) struct ControlGraceWriter<'a, W> {
    inner: &'a W,
    pending: &'a BTreeMap<WindowId, PendingControlAction>,
}

impl<'a, W> ControlGraceWriter<'a, W> {
    pub(super) fn new(inner: &'a W, pending: &'a BTreeMap<WindowId, PendingControlAction>) -> Self {
        Self { inner, pending }
    }
}

impl<W: WindowWriting> WindowWriting for ControlGraceWriter<'_, W> {
    fn place(
        &self,
        window_id: WindowId,
        frame: spool_domain::Rect,
        clamping: bool,
    ) -> Result<(), WindowWriteError> {
        if self.pending.contains_key(&window_id) {
            return Ok(());
        }
        self.inner.place(window_id, frame, clamping)
    }

    fn place_animated(
        &self,
        window_id: WindowId,
        frame: spool_domain::Rect,
    ) -> Result<(), WindowWriteError> {
        if self.pending.contains_key(&window_id) {
            return Ok(());
        }
        self.inner.place_animated(window_id, frame)
    }

    fn place_animated_for_pid(
        &self,
        pid: spool_domain::ProcessId,
        window_id: WindowId,
        frame: spool_domain::Rect,
    ) -> Result<(), WindowWriteError> {
        if self.pending.contains_key(&window_id) {
            return Ok(());
        }
        self.inner.place_animated_for_pid(pid, window_id, frame)
    }

    fn place_interactive(
        &self,
        window_id: WindowId,
        frame: spool_domain::Rect,
    ) -> Result<(), WindowWriteError> {
        if self.pending.contains_key(&window_id) {
            return Ok(());
        }
        self.inner.place_interactive(window_id, frame)
    }

    fn place_interactive_animated(
        &self,
        window_id: WindowId,
        frame: spool_domain::Rect,
    ) -> Result<(), WindowWriteError> {
        if self.pending.contains_key(&window_id) {
            return Ok(());
        }
        self.inner.place_interactive_animated(window_id, frame)
    }

    fn park(&self, window_id: WindowId, frame: spool_domain::Rect) -> Result<(), WindowWriteError> {
        if self.pending.contains_key(&window_id) {
            return Ok(());
        }
        self.inner.park(window_id, frame)
    }

    fn park_interactive(
        &self,
        window_id: WindowId,
        frame: spool_domain::Rect,
    ) -> Result<(), WindowWriteError> {
        if self.pending.contains_key(&window_id) {
            return Ok(());
        }
        self.inner.park_interactive(window_id, frame)
    }

    fn raise(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.inner.raise(window_id)
    }

    fn activate(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.inner.activate(window_id)
    }

    fn minimize(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.inner.minimize(window_id)
    }

    fn press_minimize_button(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.inner.press_minimize_button(window_id)
    }

    fn press_fullscreen_button(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.inner.press_fullscreen_button(window_id)
    }

    fn close(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.inner.close(window_id)
    }
}

/// Whether `candidate` could take a pointer press at `point` instead of the
/// stand-in `target`.
///
/// Any window from another process can. A window of Spool's own process only
/// can when it is a presented stand-in: every other Spool window -- the
/// Floating interaction overlay and its decorations -- carries a private
/// WindowServer event shape, so its CoreGraphics bounds say nothing about
/// whether it owns a click. Counting those would refuse every control press on
/// a Space that has an overlay, which is most of them. The WindowServer also
/// skips fully transparent windows when it hit tests, so an invisible helper
/// window is not a blocker either.
fn window_can_own_a_press(
    candidate: &Window,
    point: Point,
    target: &Window,
    stand_ins: &BTreeSet<WindowId>,
) -> bool {
    if !candidate.is_on_screen {
        return false;
    }
    let Some(bounds) = candidate.cg_bounds else {
        return false;
    };
    if !contains_point(bounds, point) {
        return false;
    }
    if candidate
        .snapshot
        .as_ref()
        .is_some_and(|snapshot| snapshot.alpha <= 0.0)
    {
        return false;
    }
    candidate.pid != target.pid || stand_ins.contains(&candidate.id)
}

/// Whether `candidate` sits in front of `target` in the window order.
///
/// The WindowServer level dominates stacking: a window at a higher level is
/// above every window at a lower one whatever the enumeration order says.
/// Within one level the list is front to back, so an earlier entry is above.
/// That index comparison is only meaningful because
/// [`spool_domain::WindowReading::window_hit_test_order`] is the on-screen
/// enumeration, the one CoreGraphics keeps in front-to-back order; filtering a
/// full inventory would leave the indices unordered.
fn window_is_above_target(
    candidate: &Window,
    candidate_index: usize,
    target: &Window,
    target_index: usize,
) -> bool {
    match candidate.layer.raw().cmp(&target.layer.raw()) {
        std::cmp::Ordering::Greater => true,
        std::cmp::Ordering::Equal => candidate_index < target_index,
        std::cmp::Ordering::Less => false,
    }
}

#[cfg(test)]
mod tests {
    use super::{ControlGraceWriter, PendingControlAction};
    use spool_domain::{Rect, StandInControlAction, WindowId, WindowWriteError, WindowWriting};
    use std::cell::RefCell;
    use std::time::{Duration, Instant};

    #[derive(Default)]
    struct RecordingWriter {
        places: RefCell<Vec<WindowId>>,
        animated_places: RefCell<Vec<WindowId>>,
        parks: RefCell<Vec<WindowId>>,
        closes: RefCell<Vec<WindowId>>,
    }

    impl WindowWriting for RecordingWriter {
        fn place(
            &self,
            window_id: WindowId,
            _frame: Rect,
            _clamping: bool,
        ) -> Result<(), WindowWriteError> {
            self.places.borrow_mut().push(window_id);
            Ok(())
        }
        fn place_animated(
            &self,
            window_id: WindowId,
            _frame: Rect,
        ) -> Result<(), WindowWriteError> {
            self.animated_places.borrow_mut().push(window_id);
            Ok(())
        }
        fn place_interactive_animated(
            &self,
            window_id: WindowId,
            _frame: Rect,
        ) -> Result<(), WindowWriteError> {
            self.animated_places.borrow_mut().push(window_id);
            Ok(())
        }
        fn park(&self, window_id: WindowId, _frame: Rect) -> Result<(), WindowWriteError> {
            self.parks.borrow_mut().push(window_id);
            Ok(())
        }
        fn raise(&self, _window_id: WindowId) -> Result<(), WindowWriteError> {
            Ok(())
        }
        fn activate(&self, _window_id: WindowId) -> Result<(), WindowWriteError> {
            Ok(())
        }
        fn minimize(&self, _window_id: WindowId) -> Result<(), WindowWriteError> {
            Ok(())
        }
        fn close(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
            self.closes.borrow_mut().push(window_id);
            Ok(())
        }
    }

    #[test]
    fn the_grace_wrapper_drops_layout_writes_for_its_window_only() {
        let writer = RecordingWriter::default();
        let pending = std::collections::BTreeMap::from([(
            WindowId(1),
            PendingControlAction {
                action: StandInControlAction::Close,
                deadline: Instant::now() + Duration::from_secs(1),
                fallback: None,
            },
        )]);
        let grace = ControlGraceWriter::new(&writer, &pending);

        grace
            .place(WindowId(1), Rect::new(0.0, 0.0, 10.0, 10.0), true)
            .unwrap();
        grace
            .place_interactive(WindowId(1), Rect::new(0.0, 0.0, 10.0, 10.0))
            .unwrap();
        grace
            .park(WindowId(1), Rect::new(0.0, 0.0, 10.0, 10.0))
            .unwrap();
        grace
            .park_interactive(WindowId(1), Rect::new(0.0, 0.0, 10.0, 10.0))
            .unwrap();
        grace
            .place_animated(WindowId(1), Rect::new(0.0, 0.0, 10.0, 10.0))
            .unwrap();
        grace
            .place_interactive_animated(WindowId(1), Rect::new(0.0, 0.0, 10.0, 10.0))
            .unwrap();
        assert!(writer.places.borrow().is_empty());
        assert!(writer.animated_places.borrow().is_empty());
        assert!(writer.parks.borrow().is_empty());

        grace
            .place(WindowId(2), Rect::new(0.0, 0.0, 10.0, 10.0), true)
            .unwrap();
        grace
            .park(WindowId(2), Rect::new(0.0, 0.0, 10.0, 10.0))
            .unwrap();
        grace
            .place_animated(WindowId(2), Rect::new(0.0, 0.0, 10.0, 10.0))
            .unwrap();
        assert_eq!(writer.places.borrow().as_slice(), &[WindowId(2)]);
        assert_eq!(writer.animated_places.borrow().as_slice(), &[WindowId(2)]);
        assert_eq!(writer.parks.borrow().as_slice(), &[WindowId(2)]);

        // Non-layout operations still reach the real writer, so the press and
        // any activation are never swallowed by the grace period.
        grace.close(WindowId(1)).unwrap();
        assert_eq!(writer.closes.borrow().as_slice(), &[WindowId(1)]);
    }
}
