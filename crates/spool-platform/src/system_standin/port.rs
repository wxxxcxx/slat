use super::helpers::{
    child_visibility, configure_effect_layer, effective_blur_radius_points, resized_child_frames,
};
use super::presenter::SystemStandInPresenter;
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
    SnapshotTarget, StandIn, StandInContent, StandInControlsPresentation,
    StandInControlsPresentationSpec, StandInLanding, StandInMode, StandInPresenter,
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
        // Timeline-aware present (ADR-0044 §2, 2026-12-04 Amendment
        // adjudication 4, Item #155): a present whose rect is an active
        // frame timeline's target is that episode's own endpoint
        // bookkeeping — the same layout episode decided the flight and
        // re-presented the cover. Re-framing here would teleport the stand-in
        // away from the frame the engine's next tick writes; content updates
        // alone must not touch the frame either way. Anything else (a rect no
        // timeline wants, a dismiss-side settle) is a genuine frame command
        // and ends the timeline's bookkeeping, the iron rule below.
        if self.frame_timeline_targets.targets(stand_in, rect) {
            // Endpoint bookkeeping or a content refresh arriving while the
            // timeline runs (for example a snapshot worker `Ready`): apply
            // the content, never the frame. The engine owns geometry for the
            // length of the timeline, and dropping the content would lose the
            // fresh capture (2026-12-04 Amendment adjudication 4; review
            // finding 1).
            self.ensure_standin(stand_in);
            let controls_spec = self.controls;
            if let Some(window) = self.windows.get_mut(&stand_in) {
                apply_content(window, content, controls_spec);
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

        if let Some(controls) = window.controls.as_mut() {
            controls.set_standin_size(spool_domain::Size::new(
                bounds.size.width,
                bounds.size.height,
            ));
        }
        apply_content(window, content, self.controls);
        // Showing a resident proxy: same order call as the old create-and-show
        // path, but the instance survives a later dismiss.
        self.proxies.show(stand_in);
    }

    /// Change a stand-in's visual mode in place. The proxy window, its number
    /// and its retained capture stay untouched; only the visibility of the
    /// traffic lights / title band and the picture's blur are updated.
    fn set_mode(&mut self, stand_in: StandIn, mode: StandInMode) {
        let stand_in = legacy_logical_to_surface(stand_in);
        self.cancel_fade(stand_in);
        self.modes.insert(stand_in, mode);
        let controls = self.controls;
        let effect_state = self.presentation.state;
        if let Some(window) = self.windows.get_mut(&stand_in) {
            apply_standin_mode(window, mode, controls, effect_state);
        }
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
    /// Destroy one proxy and its stand-in content. The daemon's wrong-Space
    /// rebuild re-presents afterwards so the new window binds to the target
    /// Space: a resident proxy keeps the Space it was first ordered in on,
    /// and ordering it in again does not rebind it (ADR-0024, which ADR-0038
    /// §5 keeps as the resident-proxy rule's only exception).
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
///
/// Captures arrive from the snapshot worker already decoded, with the
/// Resident blur pre-baked alongside the sharp pixels. The effective radius is
/// still chosen from the stand-in's current mode and the controls spec, then
/// cached by `(capture, radius)` so a repeated present or a mode switch over
/// the same capture does no extra worker capture or main-thread blur.
fn apply_content(
    window: &mut StandInWindow,
    content: StandInContent,
    controls_spec: StandInControlsPresentationSpec,
) {
    let visibility = child_visibility(&content);
    window.snapshot_view.setHidden(visibility.snapshot_hidden);
    window.icon_view.setHidden(visibility.icon_hidden);
    match content {
        StandInContent::Snapshot(Some(screenshot)) => {
            let blur_radius = effective_blur_radius_pixels(window, controls_spec, &screenshot);
            let Some((decoded_now, picture)) =
                window.snapshot_picture.picture(&screenshot, blur_radius)
            else {
                // The capture could not be decoded: clear the stale picture
                // instead of leaving an old frame up as if it were current.
                clear_picture(window);
                return;
            };
            let applied_radius = picture.blur_radius;
            let view_image = picture.view_image.clone();
            let band_image = picture.image.clone();
            install_picture(window, decoded_now, applied_radius, view_image, band_image);
        }
        StandInContent::Snapshot(None) => {
            // Keep the last frame while the worker refreshes the proxy. The
            // image is stretched to the new bounds by AppKit. With no frame
            // yet this leaves the backdrop and badge visible.
        }
        StandInContent::Blank => {
            // Explicit failure placeholder: clear the picture layer and the
            // retained capture so no stale frame can be reused.
            clear_picture(window);
        }
    }
}

fn effective_blur_radius_pixels(
    window: &StandInWindow,
    controls_spec: StandInControlsPresentationSpec,
    screenshot: &spool_domain::WindowScreenshot,
) -> usize {
    let points = effective_blur_radius_points(window.mode, controls_spec);
    let point_width = window.effect_view.bounds().size.width;
    crate::snapshot_blur::blur_radius_pixels(points, screenshot.pixel_width, point_width)
}

/// Update an existing proxy's visual mode in place: hide the controls and band
/// views for Transition, restore them for Resident, and re-render the retained
/// capture at the newly effective blur radius.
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
    controls_spec: StandInControlsPresentationSpec,
    effect_state: PresentationState,
) {
    window.mode = mode;
    let transition = mode == StandInMode::Transition;
    window
        .effect_view
        .setState(standin_effect_state(mode, effect_state));
    window.band_view.setHidden(transition);
    window.controls_view.setHidden(transition);
    let blur_radius = effective_blur_radius_points(mode, controls_spec);
    let Some(screenshot) = window.snapshot_picture.source_screenshot() else {
        return;
    };
    let point_width = window.effect_view.bounds().size.width;
    let radius =
        crate::snapshot_blur::blur_radius_pixels(blur_radius, screenshot.pixel_width, point_width);
    let Some((decoded_now, picture)) = window.snapshot_picture.rerender(radius) else {
        return;
    };
    let applied_radius = picture.blur_radius;
    let view_image = picture.view_image.clone();
    let band_image = picture.image.clone();
    install_picture(window, decoded_now, applied_radius, view_image, band_image);
}

fn install_picture(
    window: &mut StandInWindow,
    decoded_now: bool,
    applied_radius: usize,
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
    window.snapshot_blur_radius = applied_radius;
}

fn clear_picture(window: &mut StandInWindow) {
    window.snapshot_view.setImage(None);
    window.snapshot_picture.clear();
    window.snapshot_blur_radius = 0;
    if let Some(controls) = window.controls.as_mut() {
        controls.set_snapshot_image(None);
    }
}
