use super::types::StandInWindow;
use crate::presentation_specs::{PresentationState, StandInPresentationSpec};
use objc2::rc::Retained;
use objc2_app_kit::{
    NSImageView, NSLayoutConstraint, NSLayoutConstraintOrientation, NSLayoutPriorityDefaultLow,
    NSView, NSVisualEffectState, NSVisualEffectView,
};
use objc2_foundation::NSArray;
use objc2_quartz_core::CALayer;
use slat_platform_api::legacy::{
    ProcessId, ReadError, Size, StandInContent, StandInMode, WindowId,
};
use std::ffi::c_void;

/// Pin all four edges of `child` to `parent` with AppKit Auto Layout so the
/// child fills `parent` automatically on every resize and animation frame.
pub(super) fn pin_edges_to_superview(child: &NSView, parent: &NSView) {
    child.setTranslatesAutoresizingMaskIntoConstraints(false);
    let constraints = NSArray::from_retained_slice(&[
        child
            .leadingAnchor()
            .constraintEqualToAnchor(&parent.leadingAnchor()),
        child
            .trailingAnchor()
            .constraintEqualToAnchor(&parent.trailingAnchor()),
        child
            .topAnchor()
            .constraintEqualToAnchor(&parent.topAnchor()),
        child
            .bottomAnchor()
            .constraintEqualToAnchor(&parent.bottomAnchor()),
    ]);
    NSLayoutConstraint::activateConstraints(&constraints);
}

/// Prevent an `NSImageView`'s intrinsic image size from resisting or inflating
/// its Auto Layout constraints when a high-DPI snapshot is installed.
pub(super) fn relax_image_view_priorities(view: &NSImageView) {
    let low = 1.0_f32;
    view.setContentHuggingPriority_forOrientation(low, NSLayoutConstraintOrientation::Horizontal);
    view.setContentHuggingPriority_forOrientation(low, NSLayoutConstraintOrientation::Vertical);
    view.setContentCompressionResistancePriority_forOrientation(
        low,
        NSLayoutConstraintOrientation::Horizontal,
    );
    view.setContentCompressionResistancePriority_forOrientation(
        low,
        NSLayoutConstraintOrientation::Vertical,
    );
}

/// Center `icon` inside `parent` as a square whose side tracks
/// `min(width * fraction, height * fraction, max_side)` purely via Auto Layout.
pub(super) fn constrain_centered_badge(
    icon: &NSImageView,
    parent: &NSView,
    presentation: StandInPresentationSpec,
) {
    icon.setTranslatesAutoresizingMaskIntoConstraints(false);
    relax_image_view_priorities(icon);
    let preferred_width = icon
        .widthAnchor()
        .constraintEqualToConstant(presentation.icon_max_side);
    preferred_width.setPriority(NSLayoutPriorityDefaultLow);
    let constraints = NSArray::from_retained_slice(&[
        icon.centerXAnchor()
            .constraintEqualToAnchor(&parent.centerXAnchor()),
        icon.centerYAnchor()
            .constraintEqualToAnchor(&parent.centerYAnchor()),
        icon.widthAnchor()
            .constraintEqualToAnchor(&icon.heightAnchor()),
        icon.widthAnchor()
            .constraintLessThanOrEqualToAnchor_multiplier(
                &parent.widthAnchor(),
                presentation.icon_side_fraction,
            ),
        icon.heightAnchor()
            .constraintLessThanOrEqualToAnchor_multiplier(
                &parent.heightAnchor(),
                presentation.icon_side_fraction,
            ),
        icon.widthAnchor()
            .constraintLessThanOrEqualToConstant(presentation.icon_max_side),
        preferred_width,
    ]);
    NSLayoutConstraint::activateConstraints(&constraints);
}

fn subview_index(effect_view: &Retained<NSVisualEffectView>, view: &NSView) -> Option<usize> {
    let pointer = std::ptr::from_ref(view).cast::<c_void>();
    effect_view
        .subviews()
        .to_vec()
        .iter()
        .position(|candidate| Retained::as_ptr(candidate).cast::<c_void>() == pointer)
}

pub(super) fn icon_is_above_snapshot(
    effect_view: &Retained<NSVisualEffectView>,
    snapshot_container: &Retained<NSView>,
    icon_view: &Retained<NSImageView>,
) -> bool {
    matches!(
        (
            subview_index(effect_view, snapshot_container),
            subview_index(effect_view, icon_view)
        ),
        (Some(snapshot), Some(icon)) if icon > snapshot
    )
}

fn layer_is_direct_sublayer(host: &CALayer, layer: &CALayer) -> bool {
    let pointer = std::ptr::from_ref(layer).cast::<c_void>();
    unsafe { host.sublayers() }.is_some_and(|sublayers| {
        sublayers
            .to_vec()
            .iter()
            .any(|candidate| Retained::as_ptr(candidate).cast::<c_void>() == pointer)
    })
}

/// The band must be a sublayer of the dedicated band overlay, and that overlay
/// must be ordered above the snapshot picture. Hosting the band on the snapshot
/// view's own layer puts it underneath AppKit's picture layer (ef1f60e9).
pub(super) fn band_is_above_snapshot(
    effect_view: &Retained<NSVisualEffectView>,
    snapshot_container: &Retained<NSView>,
    band_view: &Retained<NSView>,
    band_layer: Option<&CALayer>,
) -> bool {
    let (Some(band_layer), Some(band_host)) = (band_layer, band_view.layer()) else {
        return false;
    };
    layer_is_direct_sublayer(&band_host, band_layer)
        && matches!(
            (
                subview_index(effect_view, snapshot_container),
                subview_index(effect_view, band_view)
            ),
            (Some(snapshot), Some(band)) if band > snapshot
        )
}

pub(super) fn configure_effect_layer(layer: &CALayer, corner_radius: f64) {
    layer.setMasksToBounds(true);
    layer.setCornerRadius(corner_radius);
}

/// Resolves the owner process whose application icon becomes the stand-in badge.
///
/// The AX window snapshot is invalidated by every observed window change, and a
/// full recapture can outlast the moment a stand-in is created. `live_window`
/// therefore routinely fails right here, and a swallowed failure used to leave
/// the badge without an image for the stand-in's whole lifetime. The
/// WindowServer still reports the owner process for the same `CGWindowID`, so
/// that record is the fallback. PID 0 is the kernel and never names a running
/// application, so it counts as unresolved.
pub(super) fn badge_owner_pid(
    stand_in: WindowId,
    ax_lookup: impl FnOnce(WindowId) -> Result<Option<ProcessId>, ReadError>,
    cg_lookup: impl FnOnce(WindowId) -> Result<Option<ProcessId>, ReadError>,
) -> Option<ProcessId> {
    ax_lookup(stand_in)
        .ok()
        .flatten()
        .filter(|pid| pid.0 > 0)
        .or_else(|| cg_lookup(stand_in).ok().flatten().filter(|pid| pid.0 > 0))
}

/// Apply one content payload to an existing stand-in's views without
/// touching any frame.
pub(super) fn apply_content(
    window: &mut StandInWindow,
    content: StandInContent,
    effect_state: PresentationState,
    fade_duration_ms: u32,
) {
    match content {
        StandInContent::Snapshot(Some(screenshot)) => {
            let Some((decoded_now, picture)) = window.snapshot_picture.picture(&screenshot) else {
                return;
            };
            let view_image = picture.view_image.clone();
            let band_image = picture.image.clone();
            install_picture(
                window,
                decoded_now,
                view_image,
                band_image,
                effect_state,
                fade_duration_ms,
            );
        }
        StandInContent::Snapshot(None) => {
            sync_effect_state(window, effect_state);
        }
    }
}

pub(super) fn standin_effect_state(
    mode: StandInMode,
    has_snapshot: bool,
    state: PresentationState,
) -> NSVisualEffectState {
    if mode == StandInMode::Transition && has_snapshot {
        // Stop live backdrop blur sampling once an opaque snapshot covers the
        // flying proxy; without a snapshot, keep translucent frosted glass.
        NSVisualEffectState::Inactive
    } else {
        crate::presentation::state(state)
    }
}

pub(super) fn sync_effect_state(window: &StandInWindow, effect_state: PresentationState) {
    let has_snapshot = window.snapshot_buffer.has_image();
    window.effect_view.setState(standin_effect_state(
        window.mode,
        has_snapshot,
        effect_state,
    ));
}

pub(super) fn apply_standin_mode(
    window: &mut StandInWindow,
    mode: StandInMode,
    effect_state: PresentationState,
) {
    window.mode = mode;
    let transition = mode == StandInMode::Transition;
    sync_effect_state(window, effect_state);
    window.band_view.setHidden(transition);
    window.controls_view.setHidden(transition);
    window.resident_chrome_view.setHidden(transition);
    sync_icon_visibility(window);
    sync_overlay_size_from_bounds(window);
}

pub(super) fn sync_icon_visibility(window: &StandInWindow) {
    let hide_in_transition =
        window.mode == StandInMode::Transition && window.snapshot_buffer.has_image();
    window.icon_view.setHidden(hide_in_transition);
}

pub(super) fn sync_overlay_size(window: &mut StandInWindow, size: Size) {
    if let Some(controls) = window.controls.as_mut() {
        controls.set_standin_size(size);
    }
    if let Some(chrome) = window.resident_chrome.as_mut() {
        chrome.set_standin_size(size);
    }
}

pub(super) fn sync_overlay_size_from_bounds(window: &mut StandInWindow) {
    let bounds = window.effect_view.bounds();
    sync_overlay_size(window, Size::new(bounds.size.width, bounds.size.height));
}

fn install_picture(
    window: &mut StandInWindow,
    decoded_now: bool,
    view_image: Retained<objc2_app_kit::NSImage>,
    band_image: objc2_core_foundation::CFRetained<objc2_core_graphics::CGImage>,
    effect_state: PresentationState,
    fade_duration_ms: u32,
) {
    if decoded_now {
        if let Some(controls) = window.controls.as_mut() {
            controls.set_snapshot_image(Some(band_image));
        }
        let mode = window.mode;
        let effect_view = window.effect_view.clone();
        let icon_view = window.icon_view.clone();
        window
            .snapshot_buffer
            .install_image(&view_image, fade_duration_ms, move || {
                effect_view.setState(standin_effect_state(mode, true, effect_state));
                icon_view.setHidden(mode == StandInMode::Transition);
            });
    } else {
        sync_effect_state(window, effect_state);
        sync_icon_visibility(window);
    }
}

#[cfg(test)]
pub(super) fn snapshot_frame(bounds: objc2_foundation::NSRect) -> objc2_foundation::NSRect {
    bounds
}

#[cfg(test)]
pub(super) fn icon_frame(
    bounds: objc2_foundation::NSRect,
    presentation: StandInPresentationSpec,
) -> objc2_foundation::NSRect {
    let icon_side = bounds
        .size
        .width
        .min(bounds.size.height)
        .mul_add(presentation.icon_side_fraction, 0.0)
        .min(presentation.icon_max_side);
    objc2_foundation::NSRect::new(
        objc2_foundation::NSPoint::new(
            (bounds.size.width - icon_side) / 2.0,
            (bounds.size.height - icon_side) / 2.0,
        ),
        objc2_foundation::NSSize::new(icon_side, icon_side),
    )
}

#[cfg(test)]
pub(super) fn resized_child_frames(
    bounds: objc2_foundation::NSRect,
    presentation: StandInPresentationSpec,
) -> (objc2_foundation::NSRect, objc2_foundation::NSRect) {
    (snapshot_frame(bounds), icon_frame(bounds, presentation))
}
