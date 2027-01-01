//! The Slot Drag Handle's floating pill grip (ADR-0043 §3 as redesigned by
//! `.scratch/window-drag-redesign/spec.md` §2.1).
//!
//! The pill is the only visible drawing the Slot Drag Handle owns: a dark
//! translucent rounded plate with a hairline light border, holding a centred
//! 3×2 grid of fine dots. The pill is also the hit rectangle, so it drives the
//! hover diff, the input shape and the drag hit test. The three interaction
//! states are color targets on the dots of this one layer tree — no state
//! machine lives here: `rest` until the daemon's reveal verdict flips, `hover`
//! while revealed, `pressed` from the content view's mouse down to mouse up so
//! the feedback lands in the frame the click lands. The layer is hidden
//! outright while the verdict is not revealed (ADR-0043 §2, ticket 142), so
//! `rest` colors nothing on screen — it only seeds the first interpolated
//! frame.

use objc2::rc::Retained;
use objc2_foundation::{NSPoint, NSRect, NSSize};
use objc2_quartz_core::CALayer;
use slat_core::PresentationColor;
use slat_platform_api::legacy::SlotDragHandlePresentationSpec;

use super::overlay::place_layer;

/// The grip's three visual states (ADR-0043 §3): `rest` before the pointer
/// hovers (the layer is hidden then, so this never paints), `hover` while the
/// daemon's reveal verdict holds, `pressed` between mouse down and mouse up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GripVisualState {
    Rest,
    Hover,
    Pressed,
}

/// The state's color and alpha, straight from the spec. Pure, so the
/// three-state mapping is a deterministic fact rather than an AppKit one.
pub(crate) fn grip_state_color(
    spec: &SlotDragHandlePresentationSpec,
    state: GripVisualState,
) -> (PresentationColor, f64) {
    match state {
        GripVisualState::Rest => (spec.rest_color, spec.rest_alpha),
        GripVisualState::Hover => (spec.hover_color, spec.hover_alpha),
        GripVisualState::Pressed => (spec.pressed_color, spec.pressed_alpha),
    }
}

/// The dot grid's centers in the hit rect's top-left visual coordinates (row
/// 0 is the top row, columns run left to right). The grid is centered in the
/// hit rect, so the actual inset is `grip_padding` plus the centering slack.
/// Pure, so the grid geometry is asserted without AppKit.
pub(crate) fn dot_centers(spec: &SlotDragHandlePresentationSpec) -> Vec<(f64, f64)> {
    let (hit_width, hit_height) = spec.hit_size;
    dot_centers_in(spec, hit_width, hit_height)
}

/// The same grid centered in an arbitrary rendered pill size. `handle_rect`
/// clamps the pill's height to the Top Gap (a 12pt gap renders 48×12), so the
/// platform re-centers the grid and the capsule radius in the placed size.
pub(crate) fn dot_centers_in(
    spec: &SlotDragHandlePresentationSpec,
    width: f64,
    height: f64,
) -> Vec<(f64, f64)> {
    let (columns, rows) = spec.dot_count;
    let first_center = |count: usize, extent_size: f64| -> f64 {
        if count == 0 {
            return extent_size / 2.0;
        }
        let extent = (count - 1) as f64 * spec.dot_spacing + spec.dot_diameter;
        (extent_size - extent).max(0.0) / 2.0 + spec.dot_diameter / 2.0
    };
    let mut centers = Vec::with_capacity(columns * rows);
    for row in 0..rows {
        for column in 0..columns {
            centers.push((
                first_center(columns, width) + column as f64 * spec.dot_spacing,
                first_center(rows, height) + row as f64 * spec.dot_spacing,
            ));
        }
    }
    centers
}

/// Build the grip layer: the pill plate itself — a rounded, dark translucent
/// container the size of the hit rect with a hairline light border — holding
/// one circle sublayer per dot, positioned through the shared `place_layer`
/// funnel and colored in the rest state. The daemon's reveal verdict and the
/// content view's press hook recolor the dots through `apply_state`; the
/// plate keeps its fill and border across every state.
pub(crate) fn slot_grip_layer(spec: &SlotDragHandlePresentationSpec, z: f64) -> Retained<CALayer> {
    let container = CALayer::new();
    container.setCornerRadius(spec.corner_radius);
    container.setMasksToBounds(true);
    container.setZPosition(z);
    container.setBackgroundColor(Some(&super::presentation::color(spec.plate_fill).CGColor()));
    container.setBorderWidth(spec.plate_border_width);
    container.setBorderColor(Some(
        &super::presentation::color(spec.plate_border).CGColor(),
    ));
    let (color, alpha) = grip_state_color(spec, GripVisualState::Rest);
    let background = super::presentation::color(color)
        .colorWithAlphaComponent(alpha)
        .CGColor();
    let (_, hit_height) = spec.hit_size;
    for (center_x, center_y) in dot_centers(spec) {
        let dot = CALayer::new();
        dot.setCornerRadius(spec.dot_diameter / 2.0);
        dot.setMasksToBounds(true);
        dot.setBackgroundColor(Some(&background));
        // CALayer geometry is bottom-left origin; the centers are top-left
        // visual coordinates, so each dot flips once into layer space.
        let frame = NSRect::new(
            NSPoint::new(
                center_x - spec.dot_diameter / 2.0,
                hit_height - center_y - spec.dot_diameter / 2.0,
            ),
            NSSize::new(spec.dot_diameter, spec.dot_diameter),
        );
        place_layer(&dot, frame);
        container.addSublayer(&dot);
    }
    container
}

/// Fit the plate and its dot grid to the pill's placed size. The rendered
/// height is `min(spec.hit_size.1, Top Gap)`, so the capsule radius clamps to
/// half the rendered height and the dots re-center vertically instead of
/// sitting 1pt off-center in a 12pt gap.
pub(crate) fn fit_rendered_size(
    container: &CALayer,
    spec: &SlotDragHandlePresentationSpec,
    width: f64,
    height: f64,
) {
    let height = height.max(0.0);
    container.setCornerRadius(spec.corner_radius.min(height / 2.0));
    // SAFETY: the container is a layer this module created and only ever
    // touches from the main thread; no Objective-C code mutates its
    // sublayers concurrently.
    let Some(sublayers) = (unsafe { container.sublayers() }) else {
        return;
    };
    let centers = dot_centers_in(spec, width.max(0.0), height);
    for (dot, (center_x, center_y)) in sublayers.to_vec().into_iter().zip(centers) {
        let frame = NSRect::new(
            NSPoint::new(
                center_x - spec.dot_diameter / 2.0,
                height - center_y - spec.dot_diameter / 2.0,
            ),
            NSSize::new(spec.dot_diameter, spec.dot_diameter),
        );
        place_layer(&dot, frame);
    }
}

/// Recolor every dot for `state`. Color changes may keep their implicit
/// animation: the states are interpolation targets (ADR-0043 §3), and the
/// enter/exit timing lives in the daemon's reveal machine, not here.
pub(crate) fn apply_state(
    container: &CALayer,
    state: GripVisualState,
    spec: &SlotDragHandlePresentationSpec,
) {
    // SAFETY: the container is a layer this module created and only ever
    // touches from the main thread; no Objective-C code mutates its
    // sublayers concurrently.
    let Some(sublayers) = (unsafe { container.sublayers() }) else {
        return;
    };
    let (color, alpha) = grip_state_color(spec, state);
    let background = super::presentation::color(color)
        .colorWithAlphaComponent(alpha)
        .CGColor();
    for dot in sublayers.to_vec() {
        dot.setBackgroundColor(Some(&background));
    }
}

#[cfg(test)]
mod tests {
    use super::{
        GripVisualState, apply_state, dot_centers, fit_rendered_size, grip_state_color,
        slot_grip_layer,
    };
    use objc2_core_graphics::CGColor;
    use slat_core::PresentationColor;
    use slat_platform_api::legacy::InteractionPresentationSpec;

    /// ADR-0043 §3: the three states map to the spec's color table, nothing
    /// else decides a grip color.
    #[test]
    fn grip_state_colors_come_from_the_spec() {
        let spec = InteractionPresentationSpec::default().slot_drag_handle;
        let cases = [
            (GripVisualState::Rest, spec.rest_color, spec.rest_alpha),
            (GripVisualState::Hover, spec.hover_color, spec.hover_alpha),
            (
                GripVisualState::Pressed,
                spec.pressed_color,
                spec.pressed_alpha,
            ),
        ];
        for (state, color, alpha) in cases {
            assert_eq!(
                grip_state_color(&spec, state),
                (color, alpha),
                "{state:?} must read its color from the spec"
            );
        }
        assert_eq!(spec.rest_color, PresentationColor::White);
        assert_eq!(spec.hover_color, PresentationColor::White);
        assert_eq!(spec.pressed_color, PresentationColor::Accent);
    }

    /// The 3×2 grid is centered in the 48×14 pill with the declared spacing:
    /// three columns one `dot_spacing` apart at x 21/24/27, two rows at y
    /// 5.5/8.5 in top-left visual coordinates (row 0 on top). Every dot's
    /// circle stays inside the pill and clear of its hairline border, so the
    /// container's rounded mask never clips one. The grid keeps well over the
    /// declared `grip_padding` on every side — the pill is a plate, not the
    /// flat bar the retired 36×10 hit rect was.
    #[test]
    fn dot_grid_is_centered_and_spaced_by_the_spec() {
        let spec = InteractionPresentationSpec::default().slot_drag_handle;
        let centers = dot_centers(&spec);
        assert_eq!(centers.len(), spec.dot_count.0 * spec.dot_count.1);

        let mut xs: Vec<f64> = centers.iter().map(|(x, _)| *x).collect::<Vec<_>>();
        let mut ys: Vec<f64> = centers.iter().map(|(_, y)| *y).collect::<Vec<_>>();
        xs.sort_by(|a, b| a.partial_cmp(b).unwrap());
        ys.sort_by(|a, b| a.partial_cmp(b).unwrap());
        xs.dedup();
        ys.dedup();

        // The declared concretes: a change to `dot_count`, `dot_spacing`,
        // `dot_diameter` or `hit_size` that moves the grid shows up here.
        assert_eq!(xs, vec![21.0, 24.0, 27.0], "columns");
        assert_eq!(ys, vec![5.5, 8.5], "rows");

        let spacing = spec.dot_spacing;
        for pair in [xs.windows(2), ys.windows(2)].into_iter().flatten() {
            assert_eq!(pair[1] - pair[0], spacing);
        }

        // The grid is centered on both axes and every dot clears the plate's
        // border, so the capsule mask never clips one.
        let half = spec.dot_diameter / 2.0;
        let (hit_width, hit_height) = spec.hit_size;
        let left = xs[0] - half;
        let right = hit_width - (xs[xs.len() - 1] + half);
        let top = ys[0] - half;
        let bottom = hit_height - (ys[ys.len() - 1] + half);
        assert!((left - right).abs() < 1e-9 && left >= spec.grip_padding);
        assert!((top - bottom).abs() < 1e-9 && top >= spec.grip_padding);
    }

    /// The pill plate is the spec made visible: a dark translucent fill, the
    /// hairline light border and the full-capsule radius. The retired grip
    /// painted only dots; the plate is what makes the handle read as a
    /// floating pill (`.scratch/window-drag-redesign/` §2.1).
    #[test]
    fn the_pill_plate_carries_its_fill_border_and_capsule_radius() {
        let spec = InteractionPresentationSpec::default().slot_drag_handle;
        let container = slot_grip_layer(&spec, 1.0);
        assert_eq!(spec.corner_radius * 2.0, spec.hit_size.1, "a full capsule");
        assert_eq!(container.cornerRadius(), spec.corner_radius);
        assert_eq!(container.borderWidth(), spec.plate_border_width);
        assert_eq!(spec.plate_border_width, 0.5, "a hairline, not an outline");
        let plate = container.backgroundColor().expect("the pill has a fill");
        assert_eq!(CGColor::alpha(Some(&plate)), 184.0 / 255.0);
        assert_eq!(spec.plate_fill, PresentationColor::Rgba(24, 26, 30, 184));
        let border = container.borderColor().expect("the pill has a border");
        assert!((CGColor::alpha(Some(&border)) - 0.25).abs() < 1.0 / 255.0);
    }

    /// The layer tree is the spec made visible: one circle sublayer per dot,
    /// each at its grid position (top-left visual coordinates flipped into
    /// CALayer's bottom-left space), the container never painted itself.
    #[test]
    fn the_grip_layer_draws_one_dot_per_spec_dot() {
        let spec = InteractionPresentationSpec::default().slot_drag_handle;
        let container = slot_grip_layer(&spec, 1.0);
        assert_eq!(container.cornerRadius(), spec.corner_radius);
        // SAFETY: the container is a test-created layer on this thread; no
        // Objective-C code mutates its sublayers concurrently.
        let sublayers =
            unsafe { container.sublayers() }.expect("the grip container holds its dots");
        assert_eq!(sublayers.len(), spec.dot_count.0 * spec.dot_count.1);
        let (hit_width, hit_height) = spec.hit_size;
        let expected = dot_centers(&spec);
        for (index, dot) in sublayers.to_vec().into_iter().enumerate() {
            let (center_x, center_y) = expected[index];
            let position = dot.position();
            assert!((position.x - center_x).abs() < 1e-9, "dot {index} x");
            assert!(
                (position.y - (hit_height - center_y)).abs() < 1e-9,
                "dot {index} y must flip into layer space"
            );
            assert_eq!(dot.bounds().size.width, spec.dot_diameter);
            assert_eq!(dot.bounds().size.height, spec.dot_diameter);
            assert_eq!(dot.cornerRadius(), spec.dot_diameter / 2.0);
        }
        // The hit rect's width rides the container's placement, not its
        // construction; the container starts unsized and is framed by the
        // overlay's `place_slot_handle` funnel.
        assert_eq!(container.bounds().size.width, 0.0);
        assert_eq!(hit_width, spec.hit_size.0);
    }

    /// The default 12pt Top Gap renders a 48×12 pill: the grid re-centers
    /// vertically and the capsule radius clamps to 6, so the dots stay
    /// centered in the visible plate instead of 1pt low.
    #[test]
    fn a_clamped_pill_recenters_its_grid_and_clamps_the_capsule_radius() {
        let spec = InteractionPresentationSpec::default().slot_drag_handle;
        let container = slot_grip_layer(&spec, 1.0);
        fit_rendered_size(&container, &spec, 48.0, 12.0);
        assert_eq!(
            container.cornerRadius(),
            6.0,
            "radius = rendered height / 2"
        );
        // SAFETY: test-created layer, main thread only.
        let sublayers = unsafe { container.sublayers() }.expect("dots exist");
        let ys = sublayers
            .to_vec()
            .into_iter()
            .map(|dot| 12.0 - dot.position().y)
            .collect::<Vec<_>>();
        for y in &ys {
            assert!(
                (y - 4.5).abs() < 1e-9 || (y - 7.5).abs() < 1e-9,
                "row y {y}"
            );
        }
        let xs = sublayers
            .to_vec()
            .into_iter()
            .map(|dot| dot.position().x)
            .collect::<Vec<_>>();
        assert!(xs.iter().any(|x| (x - 24.0).abs() < 1e-9));
    }

    /// `apply_state` is the only recolor path: every dot moves to the
    /// state's alpha (the color table itself is asserted purely above).
    #[test]
    fn apply_state_recolors_every_dot() {
        let spec = InteractionPresentationSpec::default().slot_drag_handle;
        let container = slot_grip_layer(&spec, 1.0);
        let rest_alpha = spec.rest_alpha;
        {
            // SAFETY: test-created layer, main thread only.
            let sublayers = unsafe { container.sublayers() }.expect("dots exist");
            for dot in sublayers.to_vec() {
                let color = dot.backgroundColor().expect("dot background set");
                assert!((CGColor::alpha(Some(&color)) - rest_alpha).abs() < 1e-9);
            }
        }
        apply_state(&container, GripVisualState::Pressed, &spec);
        {
            // SAFETY: test-created layer, main thread only.
            let sublayers = unsafe { container.sublayers() }.expect("dots exist");
            for dot in sublayers.to_vec() {
                let color = dot.backgroundColor().expect("dot background set");
                assert_eq!(CGColor::alpha(Some(&color)), spec.pressed_alpha);
            }
        }
        apply_state(&container, GripVisualState::Hover, &spec);
        {
            // SAFETY: test-created layer, main thread only.
            let sublayers = unsafe { container.sublayers() }.expect("dots exist");
            for dot in sublayers.to_vec() {
                let color = dot.backgroundColor().expect("dot background set");
                assert!((CGColor::alpha(Some(&color)) - spec.hover_alpha).abs() < 1e-9);
            }
        }
    }
}
