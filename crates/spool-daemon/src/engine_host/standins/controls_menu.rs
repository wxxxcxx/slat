use super::controls::{OpenControlMenu, menu_item_is_enabled, menu_items};
use super::*;
use spool_domain::{
    DirtyReason, Point, StandInControl, StandInControlMenuAction, StandInControlMenuPresentation,
    StandInControlMenuPresentationItem, standin_control_cluster, standin_control_menu_layout,
};
use std::time::Instant;

impl<D, W, G> EngineHost<D, W, G>
where
    D: EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    #[cfg(test)]
    pub(in crate::engine_host) fn controls_are_pending_for(&self, window: WindowId) -> bool {
        self.controls.is_pending(window)
    }

    /// Whether the pointer currently rests on a presented stand-in in the
    /// pointer's Visible Space. Hover itself is presentation-only, so this
    /// never diagnoses a Space refusal.
    ///
    /// While a Control Menu is open, the pointer counts as inside as long as it
    /// stays within the stand-in or the menu, so choosing a row does not fade
    /// the cluster out from under the user.
    pub(in crate::engine_host) fn update_standin_control_hover(&mut self, point: Point) {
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
    pub(super) fn pointer_is_on_open_menu(&mut self, point: Point) -> bool {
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
    pub(in crate::engine_host) fn update_standin_control_menu(&mut self) {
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

    pub(super) fn open_standin_control_menu(&mut self, window: WindowId) {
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
    pub(super) fn standin_screen_rect(&self, standin: Rect) -> Option<Rect> {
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

    pub(in crate::engine_host) fn close_standin_control_menu(&mut self) {
        if let Some(menu) = self.controls.menu.take() {
            self.standins.present_control_menu(menu.window, None);
        }
        self.controls.pressed_menu_item = None;
        self.controls.menu_hover_since = None;
    }

    pub(in crate::engine_host) fn present_standin_control_menu(&mut self, window: WindowId) {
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

    pub(super) fn menu_item_at(
        &self,
        point: Point,
    ) -> Option<(WindowId, StandInControlMenuAction)> {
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
    pub(in crate::engine_host) fn hide_standin_controls(&mut self) {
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
    pub(in crate::engine_host) fn clear_standin_controls(&mut self) {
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
    pub(in crate::engine_host) fn reset_standin_controls(&mut self) {
        self.clear_standin_controls();
        self.controls.capabilities.clear();
        self.controls.stale_capabilities.clear();
        self.controls.pending.clear();
        self.sync_control_grace();
    }
}
