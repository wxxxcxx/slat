use super::helpers::{child_visibility, configure_effect_layer, resized_child_frames};
use super::presenter::SystemStandInPresenter;
use super::types::StandInWindow;
use crate::snapshot_blur;
use crate::standin_menu::StandInMenuPanel;
use objc2::AnyThread;
use objc2_app_kit::NSImage;
use objc2_foundation::{NSData, NSPoint, NSRect, NSSize};
use spool_domain::{
    ProxyInventory, Rect, SnapshotTarget, StandIn, StandInContent, StandInControlMenuPresentation,
    StandInControlsPresentation, StandInControlsPresentationSpec, StandInLanding, StandInPresenter,
    WindowId, WindowScreenshot,
};
use std::ffi::c_void;

impl StandInPresenter for SystemStandInPresenter {
    fn present(&mut self, stand_in: StandIn, rect: Rect, content: StandInContent) {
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
            let controls = self.controls;
            if let Some(window) = self.windows.get_mut(&stand_in) {
                apply_content(window, content, controls);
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

    fn dismiss(&mut self, stand_in: StandIn) {
        // The menu is a child of the stand-in window; hiding the parent while
        // leaving the panel ordered in would strand it on screen.
        if self.menu_standin == Some(stand_in) {
            self.hide_control_menu();
        }
        // A timeline of a dismissed stand-in can never land: drop its
        // bookkeeping with the window.
        self.frame_timeline_targets.end(stand_in);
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
                self.frame_timeline_targets.end(stand_in);
                self.windows.remove(&stand_in);
                self.proxies.hide(stand_in);
            }
            StandInLanding::KeepShown => {
                self.keep_shown(stand_in);
            }
        }
    }

    fn begin_stand_in_frame_timeline(&mut self, stand_in: StandIn, target: Rect) {
        // The engine owns the stand-in's frame from here: record the rect its
        // timeline heads for, so a present at that rect applies content only
        // (2026-12-04 Amendment adjudication 4).
        self.frame_timeline_targets.begin(stand_in, target);
    }

    /// One interpolated frame, written directly to Spool's own `NSWindow`
    /// (ADR-0046 as amended by Item #155). No AppKit animation is started, no
    /// `animationDuration` is set and no `animator()` proxy is used: the
    /// engine's tick is the only thing moving this window, exactly like the
    /// real windows it shares the timeline with. The effect view resizes with
    /// the window and its children track it by autoresizing, so the frame
    /// write is the whole cost of a tick.
    fn set_stand_in_frame(&mut self, stand_in: StandIn, rect: Rect) -> bool {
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

    fn end_stand_in_frame_timeline(&mut self, stand_in: StandIn) {
        self.frame_timeline_targets.end(stand_in);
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
///
/// The capture is blurred here, once per captured frame and never per frame of
/// a layout timeline (Item #159): the radius is the configured points value
/// scaled by the backing scale the capture was taken at, so a 2x display
/// softens twice as many pixels for the same visual radius.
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
            let point_width = window.snapshot_view.frame().size.width;
            let radius = snapshot_blur_radius(&controls_spec, &screenshot, point_width);
            let decoded = snapshot_blur::decode_png(&screenshot.data);
            let blurred = match (&decoded, radius) {
                (Some(image), radius) if radius > 0 => snapshot_blur::blur_image(image, radius),
                _ => None,
            };
            match blurred.as_ref() {
                Some(image) => {
                    let image = NSImage::initWithCGImage_size(
                        NSImage::alloc(),
                        image,
                        NSSize::new(
                            f64::from(screenshot.pixel_width),
                            f64::from(screenshot.pixel_height),
                        ),
                    );
                    window.snapshot_view.setImage(Some(&image));
                }
                // Blur off keeps today's presentation path byte for byte: the
                // capture's own PNG is handed to `NSImageView` unchanged.
                None => {
                    let data = unsafe {
                        NSData::dataWithBytes_length(
                            screenshot.data.as_ptr() as *const c_void,
                            screenshot.data.len(),
                        )
                    };
                    if let Some(image) = NSImage::initWithData(NSImage::alloc(), &data) {
                        window.snapshot_view.setImage(Some(&image));
                    }
                }
            }
            window.snapshot_blur_radius = if blurred.is_some() { radius } else { 0 };
            if let Some(controls) = window.controls.as_mut() {
                // The band crops the same source the picture shows.
                controls.set_snapshot_image(blurred.or(decoded));
            }
        }
        StandInContent::Snapshot(None) => {
            // Keep the last frame while the worker refreshes the proxy. The
            // image is stretched to the new bounds by AppKit. With no frame
            // yet this leaves the backdrop and badge visible.
        }
    }
}

/// Pixel radius the captured frame needs on its way to the layer.
///
/// Blur off (`standinControls.enabled = false`, `blur = false`, or a zero
/// radius) leaves the picture exactly as captured, so this answers 0 and the
/// caller keeps today's decode path.
fn snapshot_blur_radius(
    spec: &StandInControlsPresentationSpec,
    screenshot: &WindowScreenshot,
    point_width: f64,
) -> usize {
    if !spec.enabled || !spec.blur {
        return 0;
    }
    snapshot_blur::blur_radius_pixels(spec.blur_radius, screenshot.pixel_width, point_width)
}
