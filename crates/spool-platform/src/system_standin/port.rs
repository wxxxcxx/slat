use super::helpers::{configure_effect_layer, resized_child_frames};
use super::presenter::SystemStandInPresenter;
use super::space_move::{ZeroFlashOps, present_zero_flash};
use super::types::StandInWindow;
use crate::identity_bridge::{legacy_logical_to_surface, legacy_surface_to_logical};
use block2::RcBlock;
use objc2::rc::Retained;
use objc2_app_kit::{
    NSAnimatablePropertyContainer, NSAnimationContext, NSVisualEffectState, NSWindow,
};
use objc2_foundation::{NSPoint, NSRect, NSSize};
use objc2_quartz_core::CAMediaTimingFunction;
use spool_domain::{
    LogicalWindowId, PresentationState, ProxyInventory, Rect, STANDIN_FLIGHT_EASING_CONTROL_POINTS,
    Size, SnapshotTarget, SpaceId, StandIn, StandInContent, StandInControlsPresentation,
    StandInLanding, StandInMode, StandInPresenter, WindowId,
};
use std::ptr::NonNull;

impl StandInPresenter for SystemStandInPresenter {
    fn present(&mut self, stand_in: StandIn, rect: Rect, content: StandInContent) {
        let stand_in = legacy_logical_to_surface(stand_in);
        self.cancel_fade(stand_in);
        let presentation = self.presentation;
        let app_kit_rect = match self.app_kit_rect(rect) {
            Ok(rect) => rect,
            Err(_) => return,
        };
        // Timeline-aware present (ADR-0044 §2, Item #155): an active target is
        // the timeline's own endpoint bookkeeping; apply content, never frame.
        if self.frame_timeline_targets.targets(stand_in, rect) {
            self.ensure_standin(stand_in);
            if let Some(window) = self.windows.get_mut(&stand_in) {
                apply_content(window, content);
                sync_overlay_size_from_bounds(window);
            }
            self.proxies.show(stand_in);
            return;
        }
        // An instant present wins over a timeline in progress: drop the
        // timeline's target bookkeeping first, so the frame write below is the
        // standing command and no later tick re-frames this stand-in toward a
        // stale target (ADR-0044 §2).
        self.frame_timeline_targets.end(stand_in);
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
        window.resident_chrome_view.setFrame(bounds);
        sync_overlay_size(window, Size::new(bounds.size.width, bounds.size.height));
        apply_content(window, content);
        // Showing a resident proxy; the instance survives a later dismiss.
        self.proxies.show(stand_in);
    }

    fn move_to_space(&mut self, stand_in: StandIn, target_space: SpaceId) -> bool {
        let stand_in = legacy_logical_to_surface(stand_in);
        if !self.proxies.is_shown(stand_in) {
            return false;
        }
        self.proxies.move_to_space(stand_in, target_space)
    }

    fn present_on_space(
        &mut self,
        stand_in: StandIn,
        target_space: SpaceId,
        rect: Rect,
        mode: StandInMode,
        content: StandInContent,
    ) -> bool {
        let surface = legacy_logical_to_surface(stand_in);
        if self.proxies.is_shown(surface) {
            if !self.move_to_space(stand_in, target_space) {
                return false;
            }
            self.set_mode(stand_in, mode);
            self.present(stand_in, rect, content);
            return true;
        }
        self.cancel_fade(surface);
        self.frame_timeline_targets.end(surface);
        let mut ops = ZeroFlash {
            presenter: self,
            logical: stand_in,
            surface,
            rect,
            mode,
            content,
        };
        present_zero_flash(&mut ops, target_space)
    }

    /// Change a stand-in's visual mode in place; proxy and capture untouched.
    fn set_mode(&mut self, stand_in: StandIn, mode: StandInMode) {
        let stand_in = legacy_logical_to_surface(stand_in);
        self.cancel_fade(stand_in);
        self.modes.insert(stand_in, mode);
        let effect_state = self.presentation.state;
        if let Some(window) = self.windows.get_mut(&stand_in) {
            apply_standin_mode(window, mode, effect_state);
        }
    }

    fn order_in_standin(&mut self, stand_in: StandIn) {
        let stand_in = legacy_logical_to_surface(stand_in);
        if !self.proxies.is_shown(stand_in) {
            return;
        }
        self.proxies.order_in(stand_in);
    }

    fn dismiss(&mut self, stand_in: StandIn) {
        let stand_in = legacy_logical_to_surface(stand_in);
        // A timeline of a dismissed stand-in can never land: drop its
        // bookkeeping with the window.
        self.frame_timeline_targets.end(stand_in);
        self.cancel_fade(stand_in);
        self.hide(stand_in);
    }

    fn dismiss_with_fade(&mut self, stand_in: StandIn, duration_ms: u64) {
        super::fade::dismiss_with_fade(self, stand_in, duration_ms);
    }
    /// Destroy one proxy and its stand-in content (wrong-Space fallback).
    fn retire(&mut self, stand_in: StandIn) {
        let stand_in = legacy_logical_to_surface(stand_in);
        self.frame_timeline_targets.end(stand_in);
        self.cancel_fade(stand_in);
        self.modes.remove(&stand_in);
        self.windows.remove(&stand_in);
        self.proxies.retire(stand_in);
    }

    /// Settle a finished presentation from the landing decision.
    ///
    /// `Hide` orders the resident proxy out and keeps the window (and its
    /// decoded picture): the same instance is reused the next time this window
    /// is presented, so a later present without a capture still shows the last
    /// one (ADR-0038 §5, Item #170). `KeepShown` leaves the proxy on screen
    /// exactly as the last `present` left it. Neither branch recreates a
    /// window.
    fn settle(&mut self, stand_in: StandIn, landing: StandInLanding) {
        match landing {
            StandInLanding::Hide => {
                self.dismiss(stand_in);
            }
            StandInLanding::KeepShown => {
                self.keep_shown(legacy_logical_to_surface(stand_in));
            }
        }
    }

    fn begin_stand_in_frame_timeline(&mut self, stand_in: StandIn, target: Rect) {
        let stand_in = legacy_logical_to_surface(stand_in);
        // The engine owns the stand-in's frame from here: record the rect its
        // timeline heads for, so a present at that rect applies content only
        // (2026-12-04 Amendment adjudication 4).
        self.frame_timeline_targets.begin(stand_in, target);
    }

    /// Write one exact frame directly to Spool's own `NSWindow` (ADR-0046 as
    /// amended by Item #155): the first takeoff position and the precise
    /// landing target, plus Split Handle drag tracking (ADR-0047 §4). In-flight
    /// transitions use [`Self::animate_stand_in_frame`] instead, so no AppKit
    /// animation is cancelled or started here. The effect view resizes with
    /// the window and its children track it by autoresizing.
    fn set_stand_in_frame(&mut self, stand_in: StandIn, rect: Rect) -> bool {
        let stand_in = legacy_logical_to_surface(stand_in);
        self.cancel_fade(stand_in);
        let Some(window) = self
            .proxies
            .get(stand_in)
            .map(|proxy| proxy.retained_window())
        else {
            return false;
        };
        let Ok(app_kit_rect) = self.app_kit_rect(rect) else {
            return false;
        };
        window.setFrame_display(app_kit_rect, true);
        if let Some(standin) = self.windows.get_mut(&stand_in) {
            sync_overlay_size(
                standin,
                Size::new(app_kit_rect.size.width, app_kit_rect.size.height),
            );
        }
        true
    }

    /// Hand one stand-in flight to AppKit's animator (ADR-0047 Amendment). The
    /// in-flight tween is first fixed at the window's current frame with a
    /// zero-duration context (retarget/interrupt), then one `NSAnimationContext`
    /// drives `window.animator().setFrame:display:YES` to the target over
    /// `duration_ms` with the owner-accepted ease-out curve.
    fn animate_stand_in_frame(
        &mut self,
        stand_in: StandIn,
        target: Rect,
        duration_ms: u64,
    ) -> bool {
        let stand_in = legacy_logical_to_surface(stand_in);
        self.cancel_fade(stand_in);
        let Some(window) = self
            .proxies
            .get(stand_in)
            .map(|proxy| proxy.retained_window())
        else {
            return false;
        };
        let Ok(app_kit_rect) = self.app_kit_rect(target) else {
            return false;
        };
        let fixed_frame = window.frame();
        if let Some(standin) = self.windows.get_mut(&stand_in) {
            sync_overlay_size(
                standin,
                Size::new(fixed_frame.size.width, fixed_frame.size.height),
            );
        }
        let cancel_window: Retained<NSWindow> = window.clone();
        NSAnimationContext::runAnimationGroup(&RcBlock::new(
            move |context: NonNull<NSAnimationContext>| {
                let context = unsafe { context.as_ref() };
                context.setDuration(0.0);
                context.setAllowsImplicitAnimation(false);
                cancel_window.animator().setFrame_display(fixed_frame, true);
            },
        ));
        let points = STANDIN_FLIGHT_EASING_CONTROL_POINTS;
        let timing = CAMediaTimingFunction::functionWithControlPoints(
            points[0], points[1], points[2], points[3],
        );
        let duration = duration_ms as f64 / 1000.0;
        let animation_window: Retained<NSWindow> = window;
        NSAnimationContext::runAnimationGroup(&RcBlock::new(
            move |context: NonNull<NSAnimationContext>| {
                let context = unsafe { context.as_ref() };
                context.setDuration(duration);
                context.setTimingFunction(Some(&timing));
                context.setAllowsImplicitAnimation(true);
                animation_window
                    .animator()
                    .setFrame_display(app_kit_rect, true);
            },
        ));
        true
    }

    fn end_stand_in_frame_timeline(&mut self, stand_in: StandIn) {
        let stand_in = legacy_logical_to_surface(stand_in);
        self.frame_timeline_targets.end(stand_in);
        let Some(frame) = self
            .proxies
            .get(stand_in)
            .map(|proxy| proxy.retained_window().frame())
        else {
            return;
        };
        if let Some(standin) = self.windows.get_mut(&stand_in) {
            sync_overlay_size(standin, Size::new(frame.size.width, frame.size.height));
        }
    }

    /// Write the proxy window's alpha directly. A fade in flight owns the
    /// alpha animator, so it is cancelled first: the lift restores full
    /// opacity before the landing fade starts and must win over an older one.
    fn set_stand_in_opacity(&mut self, stand_in: StandIn, alpha: f64) {
        let stand_in = legacy_logical_to_surface(stand_in);
        self.cancel_fade(stand_in);
        if let Some(window) = self
            .proxies
            .get(stand_in)
            .map(|proxy| proxy.retained_window())
        {
            window.setAlphaValue(alpha.clamp(0.0, 1.0));
        }
    }

    fn set_controls_visible(&mut self, stand_in: StandIn, visible: bool) {
        let stand_in = legacy_logical_to_surface(stand_in);
        if self.mode_of(stand_in) == StandInMode::Transition {
            // Transition forces the controls and title band hidden regardless
            // of hover or focus events.
            return;
        }
        if let Some(controls) = self
            .windows
            .get_mut(&stand_in)
            .and_then(|window| window.controls.as_mut())
        {
            controls.set_visible(visible);
        }
    }

    fn present_controls(&mut self, stand_in: StandIn, controls: StandInControlsPresentation) {
        let stand_in = legacy_logical_to_surface(stand_in);
        if self.mode_of(stand_in) == StandInMode::Transition {
            return;
        }
        if let Some(layers) = self
            .windows
            .get_mut(&stand_in)
            .and_then(|window| window.controls.as_mut())
        {
            layers.present(&controls);
        }
    }

    fn register_snapshot(&mut self, _stand_in: StandIn, _target: SnapshotTarget) {}

    fn unregister_snapshot(&mut self, _stand_in: StandIn) {}

    fn stand_in_window_number(&self, stand_in: StandIn) -> Option<LogicalWindowId> {
        let stand_in = legacy_logical_to_surface(stand_in);
        self.window_attributes(stand_in)
            .map(|facts| legacy_surface_to_logical(facts.window_id))
    }

    fn stand_in_window_frame(&self, stand_in: StandIn) -> Option<Rect> {
        let stand_in = legacy_logical_to_surface(stand_in);
        self.window_frame(stand_in)
    }

    /// Order every proxy out and drop it (daemon shutdown).
    fn retire_all(&mut self) {
        SystemStandInPresenter::retire_all(self);
    }

    fn proxy_inventory(&self) -> ProxyInventory {
        SystemStandInPresenter::proxy_inventory(self)
    }
}

struct ZeroFlash<'a> {
    presenter: &'a mut SystemStandInPresenter,
    logical: StandIn,
    surface: WindowId,
    rect: Rect,
    mode: StandInMode,
    content: StandInContent,
}

impl ZeroFlashOps for ZeroFlash<'_> {
    fn create_at_offscreen(&mut self) {
        self.presenter.modes.insert(self.surface, self.mode);
        self.presenter.ensure_standin(self.surface);
        if let Some(proxy) = self.presenter.proxies.get(self.surface) {
            let frame = NSRect::new(
                NSPoint::new(-10000.0, -10000.0),
                NSSize::new(self.rect.size.width, self.rect.size.height),
            );
            proxy.window().setFrame_display(frame, false);
        }
    }

    fn set_alpha(&mut self, alpha: f64) {
        if let Some(proxy) = self.presenter.proxies.get(self.surface) {
            proxy.window().setAlphaValue(alpha);
        }
    }

    fn apply_content_and_chrome(&mut self) {
        let state = self.presenter.presentation.state;
        let mode = self.mode;
        if let Some(window) = self.presenter.windows.get_mut(&self.surface) {
            apply_content(window, self.content.clone());
            apply_standin_mode(window, mode, state);
        }
    }

    fn order_front(&mut self) {
        self.presenter.proxies.show(self.surface);
    }

    fn move_to_space(&mut self, target_space: SpaceId) -> bool {
        let Some(number) = self
            .presenter
            .proxies
            .get(self.surface)
            .map(|proxy| proxy.window().windowNumber())
            .filter(|number| *number > 0)
        else {
            return false;
        };
        crate::skylight::move_window_to_space(WindowId(number as u32), target_space).is_ok()
    }

    fn set_frame(&mut self) {
        self.presenter
            .present(self.logical, self.rect, self.content.clone());
    }

    fn retire_created(&mut self) {
        StandInPresenter::retire(self.presenter, self.logical);
    }
}

/// Apply one content payload to an existing stand-in's views without
/// touching any frame. Shared by the full `present` (after its frame and
/// child geometry) and the flight-aware branch (whose frame AppKit owns for
/// the length of the animation).
fn apply_content(window: &mut StandInWindow, content: StandInContent) {
    match content {
        StandInContent::Snapshot(Some(screenshot)) => {
            let Some((decoded_now, picture)) = window.snapshot_picture.picture(&screenshot) else {
                // The capture could not be decoded: keep the last installed
                // picture untouched. A never-imaged window stays in its
                // initial no-image state; there is no clear path.
                return;
            };
            let view_image = picture.view_image.clone();
            let band_image = picture.image.clone();
            install_picture(window, decoded_now, view_image, band_image);
        }
        StandInContent::Snapshot(None) => {
            // Keep the last frame while the worker refreshes the proxy. The
            // image is stretched to the new bounds by AppKit. With no frame
            // yet this leaves the backdrop and badge visible.
        }
    }
}

/// Update an existing proxy's visual mode in place: hide the controls, band and
/// resident chrome for Transition, restore them for Resident, and sync the
/// overlay layers to the current bounds.
pub(super) fn standin_effect_state(
    mode: StandInMode,
    state: PresentationState,
) -> NSVisualEffectState {
    if mode == StandInMode::Transition {
        // Stop live backdrop blur sampling while the stand-in flies.
        NSVisualEffectState::Inactive
    } else {
        crate::presentation::state(state)
    }
}

pub(super) fn apply_standin_mode(
    window: &mut StandInWindow,
    mode: StandInMode,
    effect_state: PresentationState,
) {
    window.mode = mode;
    let transition = mode == StandInMode::Transition;
    window
        .effect_view
        .setState(standin_effect_state(mode, effect_state));
    window.band_view.setHidden(transition);
    window.controls_view.setHidden(transition);
    window.resident_chrome_view.setHidden(transition);
    sync_overlay_size_from_bounds(window);
}

/// Sync the controls and resident chrome layers to the stand-in size.
fn sync_overlay_size(window: &mut StandInWindow, size: Size) {
    if let Some(controls) = window.controls.as_mut() {
        controls.set_standin_size(size);
    }
    if let Some(chrome) = window.resident_chrome.as_mut() {
        chrome.set_standin_size(size);
    }
}

fn sync_overlay_size_from_bounds(window: &mut StandInWindow) {
    let bounds = window.effect_view.bounds();
    sync_overlay_size(window, Size::new(bounds.size.width, bounds.size.height));
}

fn install_picture(
    window: &mut StandInWindow,
    decoded_now: bool,
    view_image: objc2::rc::Retained<objc2_app_kit::NSImage>,
    band_image: objc2_core_foundation::CFRetained<objc2_core_graphics::CGImage>,
) {
    if decoded_now {
        window.snapshot_view.setImage(Some(&view_image));
        if let Some(controls) = window.controls.as_mut() {
            // The band crops the same source the picture shows.
            controls.set_snapshot_image(Some(band_image));
        }
    }
}
