use super::geometry::StandInControlClusterLayout;
use crate::presentation_specs::StandInControlsPresentationSpec;
use slat_core::{Rect, Size};
use slat_platform_api::StandInControl;

/// The hover band that covers the snapshot's own traffic lights.
///
/// The band is clamped to the stand-in bounds and is returned even when the
/// stand-in is too small for the control cluster: covering the snapshot's
/// lights must not depend on the buttons fitting.
pub fn standin_control_band(standin: Rect, spec: &StandInControlsPresentationSpec) -> Option<Rect> {
    if !spec.enabled {
        return None;
    }
    let width = spec.band_width.min(standin.size.width).max(0.0);
    let height = spec.band_height.min(standin.size.height).max(0.0);
    if width <= 0.0 || height <= 0.0 {
        return None;
    }
    Some(Rect::new(standin.origin.x, standin.origin.y, width, height))
}

/// The band area that must keep the veil at full strength: the three-control
/// cluster plus every button's hit padding.
///
/// The snapshot's baked-in traffic lights sit underneath the drawn cluster, so
/// the band's alpha ramp may only start fading once this whole area is
/// covered. The returned size is in stand-in-local points with a top-left
/// origin, matching the cluster layout. A control whose attribute is missing
/// still leaves the snapshot's own light in place, so the plateau is always
/// sized for the full [`StandInControl::ALL`] cluster.
pub fn standin_control_plateau_size(spec: &StandInControlsPresentationSpec) -> Size {
    let count = StandInControl::ALL.len() as f64;
    // The row is centred in the design band, so the hit envelope runs from the
    // band's top edge to the row's bottom plus its hit padding.
    let vertical_extent = (spec.band_height + spec.button_diameter) / 2.0;
    Size::new(
        spec.leading_inset
            + count * spec.button_diameter
            + (count - 1.0) * spec.button_gap
            + spec.button_hit_padding,
        vertical_extent + spec.button_hit_padding,
    )
}

/// The vertical offset that centres a button in the band.
///
/// The band hugs the stand-in's top-left corner and its height is clamped to
/// the stand-in bounds, exactly like [`standin_control_band`]. Centring in the
/// design band therefore only uses the configured band height; a stand-in
/// shorter than the design band clamps the row a little lower, but the cluster
/// only exists on stand-ins tall enough for the buttons to fit.
fn button_vertical_inset(spec: &StandInControlsPresentationSpec, standin: Rect) -> f64 {
    let band_height = spec.band_height.min(standin.size.height).max(0.0);
    ((band_height - spec.button_diameter) / 2.0).max(0.0)
}

/// The control cluster inside one stand-in, or `None` when the stand-in is
/// smaller than the configured minimum (only the band is drawn then).
pub fn standin_control_cluster(
    standin: Rect,
    controls: &[StandInControl],
    spec: &StandInControlsPresentationSpec,
) -> Option<StandInControlClusterLayout> {
    if !spec.enabled || controls.is_empty() {
        return None;
    }
    if standin.size.width < spec.minimum_standin_width
        || standin.size.height < spec.minimum_standin_height
    {
        return None;
    }
    let mut buttons = Vec::with_capacity(controls.len());
    let mut hit_rects = Vec::with_capacity(controls.len());
    let mut x = standin.origin.x + spec.leading_inset;
    let y = standin.origin.y + button_vertical_inset(spec, standin);
    for control in controls {
        let frame = Rect::new(x, y, spec.button_diameter, spec.button_diameter);
        buttons.push((*control, frame));
        hit_rects.push((
            *control,
            Rect::new(
                frame.origin.x - spec.button_hit_padding,
                frame.origin.y - spec.button_hit_padding,
                frame.size.width + spec.button_hit_padding * 2.0,
                frame.size.height + spec.button_hit_padding * 2.0,
            ),
        ));
        x += spec.button_diameter + spec.button_gap;
    }
    Some(StandInControlClusterLayout { buttons, hit_rects })
}
