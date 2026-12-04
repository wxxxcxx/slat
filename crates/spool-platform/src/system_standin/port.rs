use super::helpers::{child_visibility, configure_effect_layer, resized_child_frames};
use super::presenter::SystemStandInPresenter;
use super::types::StandInWindow;
use crate::standin_menu::StandInMenuPanel;
use block2::RcBlock;
use objc2::AnyThread;
use objc2_app_kit::{NSAnimatablePropertyContainer, NSAnimationContext, NSImage};
use objc2_foundation::{NSData, NSDictionary, NSPoint, NSRect, NSSize};
use objc2_quartz_core::{CAMediaTimingFunction, kCAMediaTimingFunctionEaseOut};
use spool_domain::{
    ProxyInventory, Rect, SnapshotTarget, StandIn, StandInContent, StandInControlMenuPresentation,
    StandInControlsPresentation, StandInLanding, StandInPresenter, WindowId,
};
use std::ffi::c_void;
use std::ptr::NonNull;

impl StandInPresenter for SystemStandInPresenter {
    fn present(&mut self, stand_in: StandIn, rect: Rect, content: StandInContent) {
        let presentation = self.presentation;
        let app_kit_rect = match self.app_kit_rect(rect) {
            Ok(rect) => rect,
            Err(_) => return,
        };
        // Flight-aware present (ADR-0044 §2, 2026-12-04 Amendment
        // adjudication 4): a present whose rect is a flight's target is
        // that flight's own endpoint bookkeeping — the same layout episode
        // decided the flight and re-presented the cover. Cancel-then-frame
        // here would teleport the stand-in and cancel the animation the
        // flight just started, reproducing the instant jump the amendment
        // removes; content updates alone must not touch the frame either
        // way. Anything else (a rect no flight wants, a dismiss-side
        // settle) is a genuine frame command and wins over any flight, the
        // iron rule below.
        if self.flight_generations.targets(stand_in, rect) {
            // Endpoint bookkeeping or a content refresh arriving while the
            // flight runs (for example a snapshot worker `Ready`): apply the
            // content, never the frame. AppKit owns the frame for the length
            // of the animation — a `setFrame` here would cancel the tween and
            // teleport the cover back, and dropping the content would lose
            // the fresh capture (2026-12-04 Amendment adjudication 4; review
            // finding 1). Geometry is owned by the frame path and by the
            // animation's autoresizing views.
            self.ensure_standin(stand_in);
            if let Some(window) = self.windows.get_mut(&stand_in) {
                apply_content(window, content);
            }
            self.proxies.show(stand_in);
            return;
        }
        // An instant present must win over a flight in progress: the frame
        // write below does not stop a running AppKit animation (spike), so
        // cancel it explicitly first (ADR-0044 §2).
        self.cancel_stand_in_animation(stand_in);
        self.ensure_standin(stand_in);
        let Some(proxy) = self.proxies.get(stand_in) else {
            return;
        };
        proxy.window().setFrame_display(app_kit_rect, true);
        let Some(window) = self.windows.get_mut(&stand_in) else {
            return;
        };
        let bounds = NSRect::new(
            NSPoint::new(0.0, 0.0),
            NSSize::new(app_kit_rect.size.width, app_kit_rect.size.height),
        );
        window.effect_view.setFrame(bounds);
        if let Some(layer) = window.effect_view.layer() {
            configure_effect_layer(&layer, presentation.corner_radius);
        }
        let (snapshot_frame, icon_frame) = resized_child_frames(bounds, presentation);
        window.snapshot_view.setFrame(snapshot_frame);
        window.icon_view.setFrame(icon_frame);
        window.band_view.setFrame(bounds);
        window.controls_view.setFrame(bounds);

        if let Some(controls) = window.controls.as_mut() {
            controls.set_standin_size(spool_domain::Size::new(
                bounds.size.width,
                bounds.size.height,
            ));
        }
        apply_content(window, content);
        // Showing a resident proxy: same order call as the old create-and-show
        // path, but the instance survives a later dismiss.
        self.proxies.show(stand_in);
    }

    fn dismiss(&mut self, stand_in: StandIn) {
        // The menu is a child of the stand-in window; hiding the parent while
        // leaving the panel ordered in would strand it on screen.
        if self.menu_standin == Some(stand_in) {
            self.hide_control_menu();
        }
        // A flight of a dismissed stand-in can never land: drop its flight
        // bookkeeping with the window.
        self.cancel_stand_in_animation(stand_in);
        // Content goes away and the proxy is retired: the daemon's Space and
        // rect convergence rebuilds a stand-in from scratch so the new window
        // binds to the target Space (ADR-0024), and that destroy path stays
        // exactly as it is today. Switching dismissal to a hide is ticket 07,
        // which also rewires the wrong-Space rebuild to retire explicitly.
        self.windows.remove(&stand_in);
        self.proxies.retire(stand_in);
    }

    /// Settle a finished presentation from the landing decision.
    ///
    /// `Hide` orders the resident proxy out and drops its stand-in content but
    /// keeps the window: the same instance (and window number) is reused the
    /// next time this window is presented (ADR-0038 §5). `KeepShown` leaves the
    /// proxy on screen exactly as the last `present` left it. Neither branch
    /// recreates a window.
    fn settle(&mut self, stand_in: StandIn, landing: StandInLanding) {
        match landing {
            StandInLanding::Hide => {
                if self.menu_standin == Some(stand_in) {
                    self.hide_control_menu();
                }
                self.cancel_stand_in_animation(stand_in);
                self.windows.remove(&stand_in);
                self.proxies.hide(stand_in);
            }
            StandInLanding::KeepShown => {
                self.keep_shown(stand_in);
            }
        }
    }

    fn animate_stand_in_frame(&mut self, stand_in: StandIn, rect: Rect, duration_ms: u64) -> bool {
        let window = self
            .proxies
            .get(stand_in)
            .map(|proxy| proxy.retained_window());
        let Some(window) = window else {
            return false;
        };
        let Ok(app_kit_rect) = self.app_kit_rect(rect) else {
            return false;
        };
        // ADR-0044 §2 iron rule: cancel first. A plain frame write does not
        // interrupt a running animation (spike), so the reset of the
        // `animations` dictionary is the cancel, and it must precede the new
        // animation unconditionally.
        self.cancel_stand_in_animation(stand_in);
        let generation = self.flight_generations.begin_flight(stand_in);
        // Record the flight's target before any frame moves: a `present`
        // re-issuing this exact rect (the same episode's endpoint
        // bookkeeping) must recognize the flight instead of canceling it
        // (2026-12-04 Amendment adjudication 4).
        self.flight_generations.set_target(stand_in, rect);
        let completions = self.completed_flights.clone();
        // The completion callback only registers the fact (ADR-0014): no
        // engine work here, the engine loop boundary drains the mailbox.
        let completion = RcBlock::new(move || {
            completions.borrow_mut().push((stand_in, generation));
        });
        let changes = RcBlock::new(move |context: NonNull<NSAnimationContext>| {
            let context = unsafe { context.as_ref() };
            context.setDuration(duration_ms as f64 / 1000.0);
            context.setTimingFunction(Some(&CAMediaTimingFunction::functionWithName(unsafe {
                kCAMediaTimingFunctionEaseOut
            })));
            // One animation interpolating origin and size together: the
            // stand-in flies and scales in the same motion (ADR-0044 §3).
            window.animator().setFrame_display(app_kit_rect, true);
        });
        NSAnimationContext::runAnimationGroup_completionHandler(&changes, Some(&completion));
        true
    }

    fn cancel_stand_in_animation(&mut self, stand_in: StandIn) {
        if let Some(proxy) = self.proxies.get(stand_in) {
            let window = proxy.window();
            // The AppKit cancel idiom: reset the window's `animations`
            // dictionary to empty. There is no removeAllAnimations on
            // NSWindow (spike research).
            unsafe { window.setAnimations(&NSDictionary::dictionary()) };
        }
        // The canceled flight's completion still fires; dropping the ACTIVE
        // generation marks it stale so the drain filters it. The counter is
        // deliberately never reset: review M1 — resetting re-seeded the
        // next flight at generation 1 and the stale completion aliased it.
        self.flight_generations.cancel_flight(stand_in);
    }

    fn drain_completed_stand_in_animations(&mut self) -> Vec<StandIn> {
        let completions = std::mem::take(&mut *self.completed_flights.borrow_mut());
        completions
            .into_iter()
            .filter(|(stand_in, generation)| {
                self.flight_generations
                    .settle_if_current(*stand_in, *generation)
            })
            .map(|(stand_in, _)| stand_in)
            .collect()
    }

    fn set_controls_visible(&mut self, stand_in: StandIn, visible: bool) {
        if let Some(controls) = self
            .windows
            .get_mut(&stand_in)
            .and_then(|window| window.controls.as_mut())
        {
            controls.set_visible(visible);
        }
    }

    fn present_controls(&mut self, stand_in: StandIn, controls: StandInControlsPresentation) {
        if let Some(layers) = self
            .windows
            .get_mut(&stand_in)
            .and_then(|window| window.controls.as_mut())
        {
            layers.present(&controls);
        }
    }

    fn present_control_menu(
        &mut self,
        stand_in: StandIn,
        menu: Option<StandInControlMenuPresentation>,
    ) {
        let Some(menu) = menu else {
            self.hide_control_menu();
            return;
        };
        // A dismissed stand-in keeps its resident proxy but has no content on
        // screen; anchoring a menu to it would strand the panel (same outcome
        // as the old removed-window path).
        if !self.windows.contains_key(&stand_in) {
            return;
        }
        let Some(parent) = self
            .proxies
            .get(stand_in)
            .map(|proxy| proxy.retained_window())
        else {
            return;
        };
        let Ok(frame) = self.app_kit_rect(menu.rect) else {
            return;
        };
        if self.menu.is_none() {
            self.menu = Some(StandInMenuPanel::new(self.marker, &self.controls));
        }
        if let Some(panel) = self.menu.as_mut() {
            panel.show(self.marker, &menu, frame, &parent, &self.controls);
        }
        self.menu_standin = Some(stand_in);
    }

    fn register_snapshot(&mut self, _stand_in: StandIn, _target: SnapshotTarget) {}

    fn unregister_snapshot(&mut self, _stand_in: StandIn) {}

    fn stand_in_window_number(&self, stand_in: StandIn) -> Option<WindowId> {
        self.window_attributes(stand_in)
            .map(|facts| facts.window_id)
    }

    fn stand_in_window_frame(&self, stand_in: StandIn) -> Option<Rect> {
        self.window_frame(stand_in)
    }

    /// Order every proxy out and drop it. Daemon shutdown retires windows;
    /// pause and Stage Manager only dismiss (hide) them.
    fn retire_all(&mut self) {
        SystemStandInPresenter::retire_all(self);
    }

    fn proxy_inventory(&self) -> ProxyInventory {
        SystemStandInPresenter::proxy_inventory(self)
    }
}

/// Apply one content payload to an existing stand-in's views without
/// touching any frame. Shared by the full `present` (after its frame and
/// child geometry) and the flight-aware branch (whose frame AppKit owns for
/// the length of the animation).
fn apply_content(window: &mut StandInWindow, content: StandInContent) {
    let visibility = child_visibility(&content);
    window.snapshot_view.setHidden(visibility.snapshot_hidden);
    window.icon_view.setHidden(visibility.icon_hidden);
    match content {
        StandInContent::Snapshot(Some(screenshot)) => {
            let data = unsafe {
                NSData::dataWithBytes_length(
                    screenshot.data.as_ptr() as *const c_void,
                    screenshot.data.len(),
                )
            };
            if let Some(image) = NSImage::initWithData(NSImage::alloc(), &data) {
                window.snapshot_view.setImage(Some(&image));
            }
            if let Some(controls) = window.controls.as_mut() {
                controls.set_snapshot(&screenshot);
            }
        }
        StandInContent::Snapshot(None) => {
            // Keep the last frame while the worker refreshes the proxy. The
            // image is stretched to the new bounds by AppKit. With no frame
            // yet this leaves the backdrop and badge visible.
        }
    }
}
