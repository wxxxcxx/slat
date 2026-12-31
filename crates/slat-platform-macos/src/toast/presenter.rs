//! The display-indexed Toast presenter.
//!
//! [`ToastRoutes`] is the pure bookkeeping: which displays own a resident
//! window, at what frame, and which one holds the in-flight Toast. It answers
//! the three questions the presenter asks — what the display set changed, what
//! a new Toast must silence, and what a global clear must retract — so those
//! answers are deterministic facts rather than side effects of AppKit calls.
//!
//! [`ToastPresenter`] applies those answers to the real windows. Global
//! latest-wins lives in [`ToastRoutes::play`]: a new Toast on one display
//! retires every other display's in-flight Toast, so at most one hint is on
//! screen at any time (`.scratch/toast-window/spec.md`).

use super::{ToastWindow, ToastWindowFacts};
use crate::presentation_specs::{ToastPresentationSpec, ToastWindowPresentationSpec};
use objc2::MainThreadMarker;
use slat_platform_api::legacy::{DisplayId, Rect, ToastText};
use std::collections::BTreeMap;

/// The window state one display contributes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct DisplayRoute {
    pub frame: Rect,
    /// Whether a Toast is in flight on this display's window.
    pub active: bool,
}

/// What one `sync` changed, display by display. The presenter applies exactly
/// these three sets and nothing else.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct SyncPlan {
    /// Displays that need a brand new resident window, with its frame.
    pub added: Vec<(DisplayId, Rect)>,
    /// Displays whose frame changed, with the new frame.
    pub updated: Vec<(DisplayId, Rect)>,
    /// Displays that are gone and must be ordered out.
    pub removed: Vec<DisplayId>,
}

/// What one Toast request must change before the target can play.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct PlayPlan {
    /// Every other display with an in-flight Toast: latest-wins silences them.
    pub cleared: Vec<DisplayId>,
    /// The target display's frame, already applied to its route.
    pub target_frame: Rect,
}

/// The routing model: one entry per display, no AppKit.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct ToastRoutes {
    displays: BTreeMap<DisplayId, DisplayRoute>,
}

impl ToastRoutes {
    /// Bring the display set up to date. New displays are added, changed
    /// frames updated, and vanished displays removed. A frame that only moves
    /// keeps the in-flight Toast (its rectangle is in engine coordinates); a
    /// size change retires it, because its box was computed against the old
    /// visible frame.
    pub(crate) fn sync(&mut self, displays: &[(DisplayId, Rect)]) -> SyncPlan {
        let mut plan = SyncPlan::default();
        for (display, frame) in displays {
            match self.displays.get_mut(display) {
                Some(route) if route.frame == *frame => {}
                Some(route) => {
                    if route.frame.size != frame.size {
                        route.active = false;
                    }
                    route.frame = *frame;
                    plan.updated.push((display.clone(), *frame));
                }
                None => {
                    self.displays.insert(
                        display.clone(),
                        DisplayRoute {
                            frame: *frame,
                            active: false,
                        },
                    );
                    plan.added.push((display.clone(), *frame));
                }
            }
        }
        let stale: Vec<DisplayId> = self
            .displays
            .keys()
            .filter(|display| !displays.iter().any(|(known, _)| known == *display))
            .cloned()
            .collect();
        for display in &stale {
            self.displays.remove(display);
        }
        plan.removed = stale;
        plan
    }

    /// Route one Toast to `display`, silencing every other in-flight Toast.
    ///
    /// An unknown display is registered on the spot with `display_frame`, so a
    /// request that arrives before the next display sync still lands.
    pub(crate) fn play(&mut self, display: &DisplayId, display_frame: Rect) -> PlayPlan {
        let mut cleared = Vec::new();
        for (other, route) in self.displays.iter_mut() {
            if other != display && route.active {
                route.active = false;
                cleared.push(other.clone());
            }
        }
        let route = self
            .displays
            .entry(display.clone())
            .or_insert(DisplayRoute {
                frame: display_frame,
                active: false,
            });
        route.frame = display_frame;
        route.active = true;
        PlayPlan {
            cleared,
            target_frame: display_frame,
        }
    }

    /// A drawing failure on `display`: nothing is in flight there any more.
    pub(crate) fn failed(&mut self, display: &DisplayId) {
        if let Some(route) = self.displays.get_mut(display) {
            route.active = false;
        }
    }

    /// Global pause / tiling off: retract every in-flight Toast, keep every
    /// resident window. Returns the displays that had something to clear.
    pub(crate) fn clear_all(&mut self) -> Vec<DisplayId> {
        let mut cleared = Vec::new();
        for (display, route) in self.displays.iter_mut() {
            if route.active {
                route.active = false;
                cleared.push(display.clone());
            }
        }
        cleared
    }

    /// Forget one display's route after its window could not be created, so
    /// the next sync retries the creation instead of treating a missing window
    /// as settled. Engineering rule 5: a failure must stay visible and
    /// retryable, never a silently lost display.
    pub(crate) fn forget(&mut self, display: &DisplayId) {
        self.displays.remove(display);
    }

    /// One display's frame, or `None` when it owns no window.
    pub(crate) fn frame(&self, display: &DisplayId) -> Option<Rect> {
        self.displays.get(display).map(|route| route.frame)
    }

    /// Whether a Toast is in flight on `display`.
    #[cfg(test)]
    pub(crate) fn is_active(&self, display: &DisplayId) -> bool {
        self.displays.get(display).is_some_and(|route| route.active)
    }

    /// The resident display set, in display-id order.
    #[cfg(test)]
    pub(crate) fn displays(&self) -> impl Iterator<Item = &DisplayId> {
        self.displays.keys()
    }
}

/// The AppKit side: one resident window per display, routed by [`ToastRoutes`].
pub(crate) struct ToastPresenter {
    window_spec: ToastWindowPresentationSpec,
    routes: ToastRoutes,
    windows: BTreeMap<DisplayId, ToastWindow>,
}

impl ToastPresenter {
    pub(crate) fn new(window_spec: ToastWindowPresentationSpec) -> Self {
        Self {
            window_spec,
            routes: ToastRoutes::default(),
            windows: BTreeMap::new(),
        }
    }

    /// Keep one resident window per active display. Called on the refresh
    /// paths that already read the display inventory, so no extra system call
    /// is added to a hot path.
    pub(crate) fn sync_displays(
        &mut self,
        marker: MainThreadMarker,
        displays: &[(DisplayId, Rect)],
    ) -> Result<(), String> {
        let plan = self.routes.sync(displays);
        let mut errors = Vec::new();
        for (display, frame) in &plan.added {
            match ToastWindow::new(marker, display.clone(), *frame, self.window_spec) {
                Ok(window) => {
                    self.windows.insert(display.clone(), window);
                }
                // The route was registered optimistically; without its
                // window it would only ever take the `updated` branch and
                // never be created again. Forget it so the next sync retries.
                Err(error) => {
                    self.routes.forget(display);
                    errors.push(error);
                }
            }
        }
        for (display, frame) in &plan.updated {
            if let Some(window) = self.windows.get_mut(display)
                && let Err(error) = window.set_frame(*frame)
            {
                errors.push(error);
            }
        }
        for display in &plan.removed {
            if let Some(window) = self.windows.remove(display) {
                window.order_out();
            }
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors.join("; "))
        }
    }

    /// Play one Toast on `display`, globally latest-wins.
    pub(crate) fn present_toast(
        &mut self,
        marker: MainThreadMarker,
        display: &DisplayId,
        display_frame: Rect,
        visible_frame: Rect,
        text: &ToastText,
        spec: &ToastPresentationSpec,
    ) -> Result<(), String> {
        let target_is_known = self.routes.frame(display).is_some();
        if !target_is_known {
            let window =
                ToastWindow::new(marker, display.clone(), display_frame, self.window_spec)?;
            self.windows.insert(display.clone(), window);
        }
        let plan = self.routes.play(display, display_frame);
        for other in &plan.cleared {
            if let Some(window) = self.windows.get_mut(other) {
                window.clear_toasts();
            }
        }
        let Some(window) = self.windows.get_mut(display) else {
            self.routes.failed(display);
            return Err(format!("no Toast window exists for display {}", display.0));
        };
        let result = window
            .set_frame(plan.target_frame)
            .and_then(|()| window.play_toast(visible_frame, text, spec));
        if result.is_err() {
            self.routes.failed(display);
            window.clear_toasts();
        }
        result
    }

    /// Retract every in-flight Toast; every resident window stays.
    pub(crate) fn clear_all(&mut self) {
        let cleared = self.routes.clear_all();
        for display in &cleared {
            if let Some(window) = self.windows.get_mut(display) {
                window.clear_toasts();
            }
        }
    }

    /// Advance every resident Toast window's tick-driven lifetimes to `now`.
    pub(crate) fn advance(&mut self, now: std::time::Instant) {
        for window in self.windows.values_mut() {
            window.advance(now);
        }
    }

    /// Earliest instant any Toast window needs the next tick.
    pub(crate) fn next_deadline(&self, frame: std::time::Duration) -> Option<std::time::Instant> {
        self.windows
            .values()
            .filter_map(|window| window.next_deadline(frame))
            .min()
    }

    /// The facts for one display's Toast window, if it has one.
    pub(crate) fn facts(&self, display: &DisplayId) -> Option<ToastWindowFacts> {
        self.windows.get(display).map(ToastWindow::facts)
    }

    /// Facts for every resident Toast window, in display-id order.
    pub(crate) fn all_facts(&self) -> Vec<ToastWindowFacts> {
        self.windows
            .keys()
            .filter_map(|display| self.facts(display))
            .collect()
    }
}
