//! The Slot Drag Handle's six-dot grip (ADR-0043 §3, ticket 03).
//!
//! The grip is the only visible drawing the Slot Drag Handle owns: a 3×2
//! grid of dots centered inside the invisible hit rectangle (a wide, flat bar
//! riding the gap above a Slot's top edge —
//! `.scratch/slot-drag-handle-top-center/spec.md`). The hit rect
//! itself drives the hover diff, the input shape and the drag hit test and
//! is never painted. The three interaction states are color targets on this
//! one layer tree — no state machine lives here: `rest` until the daemon's
//! reveal verdict flips, `hover` while revealed, `pressed` from the content
//! view's mouse down to mouse up so the feedback lands in the frame the
//! click lands. The layer is hidden outright while the verdict is not
//! revealed (ADR-0043 §2, ticket 142), so `rest` colors nothing on screen —
//! it only seeds the first interpolated frame.

use objc2::rc::Retained;
use objc2_foundation::{NSPoint, NSRect, NSSize};
use objc2_quartz_core::CALayer;
use spool_domain::{PresentationColor, SlotDragHandlePresentationSpec};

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
    let (columns, rows) = spec.dot_count;
    let (hit_width, hit_height) = spec.hit_size;
    let first_center = |count: usize, hit: f64| -> f64 {
        if count == 0 {
            return hit / 2.0;
        }
        let extent = (count - 1) as f64 * spec.dot_spacing + spec.dot_diameter;
        (hit - extent).max(0.0) / 2.0 + spec.dot_diameter / 2.0
    };
    let mut centers = Vec::with_capacity(columns * rows);
    for row in 0..rows {
        for column in 0..columns {
            centers.push((
                first_center(columns, hit_width) + column as f64 * spec.dot_spacing,
                first_center(rows, hit_height) + row as f64 * spec.dot_spacing,
            ));
        }
    }
    centers
}

/// Build the grip layer: a transparent container the size of the hit rect
/// (the container itself is never painted) holding one circle sublayer per
/// dot, positioned through the shared `place_layer` funnel and colored in
/// the rest state. The daemon's reveal verdict and the content view's press
/// hook recolor it through `apply_state`.
pub(crate) fn slot_grip_layer(spec: &SlotDragHandlePresentationSpec, z: f64) -> Retained<CALayer> {
    let container = CALayer::new();
    container.setCornerRadius(spec.corner_radius);
    container.setMasksToBounds(true);
    container.setZPosition(z);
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
    use super::{GripVisualState, apply_state, dot_centers, grip_state_color, slot_grip_layer};
    use objc2_core_graphics::CGColor;
    use spool_domain::{InteractionPresentationSpec, PresentationColor};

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

    /// The 3×2 grid is centered in the 36×10 hit rect with the declared
    /// spacing: three columns one `dot_spacing` apart at x 14/18/22, two rows
    /// at y 3/7 in top-left visual coordinates (row 0 on top). The columns
    /// keep far more than the declared `grip_padding` on both sides; the rows
    /// keep 1.5pt on both sides, less than `grip_padding`, because the flat
    /// 10pt bar cannot hold 2 × 3pt dots 4pt apart plus 3pt of padding at each
    /// end. Every dot's circle stays inside the hit rect, so the container's
    /// rounded mask never clips one.
    #[test]
    fn dot_grid_is_centered_and_spaced_by_the_spec() {
        let spec = InteractionPresentationSpec::default().slot_drag_handle;
        let centers = dot_centers(&spec);
        assert_eq!(centers.len(), spec.dot_count.0 * spec.dot_count.1);

        let xs: Vec<f64> = centers.iter().map(|(x, _)| *x).collect::<Vec<_>>();
        let ys: Vec<f64> = centers.iter().map(|(_, y)| *y).collect::<Vec<_>>();
        let spacing = spec.dot_spacing;
        let centered = |mut values: Vec<f64>, hit: f64| {
            values.sort_by(|a, b| a.partial_cmp(b).unwrap());
            let extent = values[values.len() - 1] - values[0];
            let left = values[0] - spec.dot_diameter / 2.0;
            let right = hit - (values[values.len() - 1] + spec.dot_diameter / 2.0);
            (left - right).abs() < 1e-9 && left >= spec.grip_padding - 1e-9 && extent >= 0.0
        };
        assert!(centered(xs.clone(), spec.hit_size.0), "columns {xs:?}");
        // Rows are centered with the same slack on both sides, but the flat
        // 10pt hit rect leaves less than `grip_padding` there.
        let extent_y = spec.dot_diameter + spec.dot_spacing;
        assert!(
            (spec.hit_size.1 - extent_y) / 2.0 >= 0.0,
            "the two rows must fit inside the hit height"
        );
        assert!(
            centered_with_slack(ys.clone(), spec.hit_size.1),
            "rows {ys:?}"
        );

        // Adjacent centers sit exactly one `dot_spacing` apart on each axis.
        let mut unique_xs = xs.clone();
        unique_xs.sort_by(|a, b| a.partial_cmp(b).unwrap());
        unique_xs.dedup();
        let mut unique_ys = ys.clone();
        unique_ys.sort_by(|a, b| a.partial_cmp(b).unwrap());
        unique_ys.dedup();

        // The declared concretes, asserted rather than described: a change to
        // `dot_count`, `dot_spacing`, `dot_diameter` or `hit_size` that moves
        // the grid shows up here with the exact expect
        assert_eq!(unique_xs, vec![14.0, 18.0, 22.0], "columns");
        assert_eq!(unique_ys, vec![3.0, 7.0], "rows");

        // No dot clips: each circle's box lies inside the hit rect on both
        // axes, so the container's `masksToBounds` never cuts a dot.
        let half = spec.dot_diameter / 2.0;
        for (x, y) in &centers {
            assert!(
                x - half >= 0.0 && x + half <= spec.hit_size.0,
                "column {x} clips the {}-wide hit rect",
                spec.hit_size.0
            );
            assert!(
                y - half >= 0.0 && y + half <= spec.hit_size.1,
                "row {y} clips the {}-tall hit rect",
                spec.hit_size.1
            );
        }
        for pair in [
            unique_xs.windows(2).collect::<Vec<_>>(),
            unique_ys.windows(2).collect::<Vec<_>>(),
        ]
        .into_iter()
        .flatten()
        {
            assert_eq!(pair[1] - pair[0], spacing);
        }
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

    fn centered_with_slack(mut values: Vec<f64>, hit: f64) -> bool {
        values.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let left = values[0] - 1.5;
        let right = hit - (values[values.len() - 1] + 1.5);
        (left - right).abs() < 1e-9 && left >= 0.0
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
