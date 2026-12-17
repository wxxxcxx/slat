use objc2::rc::Retained;
use objc2_app_kit::{NSImageView, NSView, NSVisualEffectView};
use objc2_foundation::{NSPoint, NSRect, NSSize};
use objc2_quartz_core::CALayer;
use spool_domain::{ProcessId, ReadError, StandInContent, StandInPresentationSpec, WindowId};
use std::ffi::c_void;

pub(super) fn snapshot_frame(bounds: NSRect) -> NSRect {
    bounds
}

pub(super) fn icon_frame(bounds: NSRect, presentation: StandInPresentationSpec) -> NSRect {
    let icon_side = bounds
        .size
        .width
        .min(bounds.size.height)
        .mul_add(presentation.icon_side_fraction, 0.0)
        .min(presentation.icon_max_side);
    NSRect::new(
        NSPoint::new(
            (bounds.size.width - icon_side) / 2.0,
            (bounds.size.height - icon_side) / 2.0,
        ),
        NSSize::new(icon_side, icon_side),
    )
}

pub(super) fn resized_child_frames(
    bounds: NSRect,
    presentation: StandInPresentationSpec,
) -> (NSRect, NSRect) {
    (snapshot_frame(bounds), icon_frame(bounds, presentation))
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
    snapshot_view: &Retained<NSImageView>,
    icon_view: &Retained<NSImageView>,
) -> bool {
    matches!(
        (
            subview_index(effect_view, snapshot_view),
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
    snapshot_view: &Retained<NSImageView>,
    band_view: &Retained<NSView>,
    band_layer: Option<&CALayer>,
) -> bool {
    let (Some(band_layer), Some(band_host)) = (band_layer, band_view.layer()) else {
        return false;
    };
    layer_is_direct_sublayer(&band_host, band_layer)
        && matches!(
            (
                subview_index(effect_view, snapshot_view),
                subview_index(effect_view, band_view)
            ),
            (Some(snapshot), Some(band)) if band > snapshot
        )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct ChildVisibility {
    pub(super) snapshot_hidden: bool,
    pub(super) icon_hidden: bool,
}

/// The badge is part of every stand-in: it marks the window as a Spool proxy
/// regardless of whether a snapshot has arrived yet.
pub(super) fn child_visibility(content: &StandInContent) -> ChildVisibility {
    let blank = matches!(content, StandInContent::Blank);
    ChildVisibility {
        snapshot_hidden: blank,
        icon_hidden: false,
    }
}

/// Effective blur radius in points from the stand-in mode and controls spec.
/// Transition always shows the sharp capture; Resident uses the configured
/// blur only while controls and blur are both enabled.
pub(super) fn effective_blur_radius_points(
    mode: spool_domain::StandInMode,
    controls: spool_domain::StandInControlsPresentationSpec,
) -> f64 {
    match mode {
        spool_domain::StandInMode::Transition => 0.0,
        spool_domain::StandInMode::Resident => {
            if controls.enabled && controls.blur {
                controls.blur_radius
            } else {
                0.0
            }
        }
    }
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
