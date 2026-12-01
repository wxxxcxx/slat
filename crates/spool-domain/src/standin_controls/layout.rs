use super::types::{
    StandInControl, StandInControlClusterLayout, StandInControlMenuLayout,
};
use crate::presentation::StandInControlsPresentationSpec;
use crate::{Point, Rect, Size};

/// The blur band that permanently covers the snapshot's own traffic lights.
///
/// The band is clamped to the stand-in bounds and is returned even when the
/// stand-in is too small for the control cluster: covering the snapshot's
/// lights must not depend on the buttons fitting.
pub fn standin_control_band(standin: Rect, spec: &StandInControlsPresentationSpec) -> Option<Rect> {
    if !spec.enabled || !spec.blur {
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
    Size::new(
        spec.leading_inset
            + count * spec.button_diameter
            + (count - 1.0) * spec.button_gap
            + spec.button_hit_padding,
        spec.top_inset + spec.button_diameter + spec.button_hit_padding,
    )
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
    let y = standin.origin.y + spec.top_inset;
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
    let menu_origin = buttons
        .iter()
        .find(|(control, _)| *control == StandInControl::Fullscreen)
        .map(|(_, button)| {
            Point::new(
                button.origin.x,
                button.origin.y + button.size.height + spec.menu_offset,
            )
        });
    Some(StandInControlClusterLayout {
        buttons,
        hit_rects,
        menu_origin,
    })
}

/// Place the Control Menu in screen coordinates.
///
/// The preferred origin is the green button's lower-left corner plus
/// `menu_offset`. A menu that would run past the screen's bottom edge flips
/// above the green button, and the result is clamped into `screen` on both
/// axes. The engine hit-tests this same rect, so the platform must draw it
/// rather than repeat the clamping itself.
pub fn standin_control_menu_layout(
    cluster: &StandInControlClusterLayout,
    item_count: usize,
    screen: Rect,
    spec: &StandInControlsPresentationSpec,
) -> Option<StandInControlMenuLayout> {
    if !spec.enabled || item_count == 0 || screen.size.width <= 0.0 || screen.size.height <= 0.0 {
        return None;
    }
    let origin = cluster.menu_origin?;
    let green = cluster.button(StandInControl::Fullscreen)?;
    let width = spec.menu_width.min(screen.size.width).max(0.0);
    let height = (spec.menu_item_height * item_count as f64).min(screen.size.height);
    if width <= 0.0 || height <= 0.0 {
        return None;
    }
    // The cluster already carries the stand-in's screen origin.
    let preferred_x = origin.x;
    let preferred_y = origin.y;
    let above_y = green.origin.y - spec.menu_offset - height;
    let lowest_y = screen.origin.y + screen.size.height - height;
    let y = if preferred_y + height <= screen.origin.y + screen.size.height {
        preferred_y
    } else {
        above_y
    };
    let x = preferred_x.clamp(
        screen.origin.x,
        (screen.origin.x + screen.size.width - width).max(screen.origin.x),
    );
    let y = y.clamp(screen.origin.y, lowest_y.max(screen.origin.y));
    let rect = Rect::new(x, y, width, height);
    let row_height = height / item_count as f64;
    let item_rects = (0..item_count)
        .map(|index| Rect::new(x, y + index as f64 * row_height, width, row_height))
        .collect();
    Some(StandInControlMenuLayout { rect, item_rects })
}
