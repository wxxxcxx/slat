//! The frame a Maximize target takes when its size limits cannot fill the
//! visible frame, and the fail-open case of an unreadable limit set.

use super::support::{fixture, fixture_for};
use crate::legacy::layout::{
    LayoutEffect, LayoutMemory, LayoutWindowReason, LayoutWindowStatus, apply_maximize_layout,
    constrained_maximize_target_rect, maximize_target_rect,
};
use crate::legacy::{LogicalWindowId, Rect, WindowLimits};
use std::collections::BTreeMap;

#[test]
fn constrained_maximize_target_rect_centres_the_largest_admissible_size() {
    let visible = Rect::new(0.0, 0.0, 1920.0, 1080.0);
    // System Settings' 800x600 cap on a 1920x1080 display.
    let limits = WindowLimits::from_sizes(None, Some(crate::legacy::Size::new(800.0, 600.0)));
    assert_eq!(
        constrained_maximize_target_rect(visible, limits),
        Some(Rect::new(560.0, 240.0, 800.0, 600.0))
    );
    // Only one axis is capped: the capped one shrinks and the other keeps the
    // visible extent, so the centre is still the visible frame's centre.
    let width_only = WindowLimits::from_sizes(None, Some(crate::legacy::Size::new(800.0, 1080.0)));
    assert_eq!(
        constrained_maximize_target_rect(visible, width_only),
        Some(Rect::new(560.0, 0.0, 800.0, 1080.0))
    );
    // A cap that reaches the target area constrains nothing: the padded
    // full-bleed rect stands.
    let roomy = WindowLimits::from_sizes(None, Some(crate::legacy::Size::new(1920.0, 1080.0)));
    assert_eq!(constrained_maximize_target_rect(visible, roomy), None);
    assert_eq!(
        constrained_maximize_target_rect(visible, WindowLimits::unconstrained()),
        None
    );
    // An unknown maximum is a missing fact, not a smaller cap.
    assert_eq!(
        constrained_maximize_target_rect(visible, WindowLimits::unknown()),
        None
    );
    // A secondary display keeps its negative origin.
    let secondary = Rect::new(-1920.0, 0.0, 1920.0, 1080.0);
    assert_eq!(
        constrained_maximize_target_rect(secondary, limits),
        Some(Rect::new(-1360.0, 240.0, 800.0, 600.0))
    );
}

#[test]
fn maximize_layout_centres_a_target_whose_limits_cannot_fill_the_visible_frame() {
    let id = LogicalWindowId(5_400_701);
    let screen = Rect::new(0.0, 0.0, 1920.0, 1080.0);
    let limits = WindowLimits::from_sizes(None, Some(crate::legacy::Size::new(800.0, 600.0)));
    let mut fixture = fixture_for(&[id], limits);
    fixture.screen = screen;
    let mut memory = LayoutMemory::default();
    let mut parked_return_frames = BTreeMap::new();

    let report = apply_maximize_layout(
        crate::legacy::layout::MaximizeLayoutContext {
            window_ids: &[id],
            target: id,
            target_was_proxy: false,
            screen_bounds: screen,
            config: &fixture.tree.config,
            desktop: &fixture.desktop,
            writer: &fixture.writer,
            diagnostics: &fixture.diagnostics,
            parked_return_frames: &mut parked_return_frames,
        },
        &mut memory,
        &mut fixture.standins,
    );

    // The target is the largest frame the application will hold, centred; a
    // full-bleed write would be clamped back and pinned at the top-left.
    let expected = Rect::new(560.0, 240.0, 800.0, 600.0);
    assert_eq!(fixture.state.borrow().windows[&id].frame, Some(expected));
    assert_eq!(
        report
            .window_results
            .iter()
            .find(|result| result.window_id == id)
            .map(|result| result.status.clone()),
        Some(LayoutWindowStatus::Written(
            LayoutWindowReason::InitialTarget
        ))
    );
    assert_eq!(
        memory.last_applied.get(&id),
        Some(&LayoutEffect::PlaceRealWindow(expected))
    );
    // The read limits are the pass's newest fact, so the next transition check
    // and the exit both judge the centred frame against them.
    assert_eq!(
        memory.known_limits(id),
        Some(limits),
        "the pass records the limits it read"
    );
}

#[test]
fn maximize_layout_keeps_the_full_bleed_target_when_the_limits_are_unreadable() {
    let id = LogicalWindowId(5_400_702);
    let screen = Rect::new(0.0, 0.0, 1920.0, 1080.0);
    let mut fixture = fixture(
        id,
        WindowLimits::from_sizes(None, Some(crate::legacy::Size::new(800.0, 600.0))),
    );
    fixture.screen = screen;
    fixture.state.borrow_mut().unreadable_limits = true;
    let mut memory = LayoutMemory::default();
    let mut parked_return_frames = BTreeMap::new();

    let report = apply_maximize_layout(
        crate::legacy::layout::MaximizeLayoutContext {
            window_ids: &[id],
            target: id,
            target_was_proxy: false,
            screen_bounds: screen,
            config: &fixture.tree.config,
            desktop: &fixture.desktop,
            writer: &fixture.writer,
            diagnostics: &fixture.diagnostics,
            parked_return_frames: &mut parked_return_frames,
        },
        &mut memory,
        &mut fixture.standins,
    );

    // A missing limit set is a missing fact (ADR-0032): the full-bleed target
    // stands and the refusal is reported instead of silently changing the
    // geometry.
    let expected = maximize_target_rect(
        screen,
        fixture.tree.config.space_padding,
        fixture.tree.config.container_padding,
    );
    assert_eq!(fixture.state.borrow().windows[&id].frame, Some(expected));
    assert_eq!(report.errors, 1);
    assert!(
        fixture
            .diagnostics
            .events
            .borrow()
            .iter()
            .any(|event| event.message.contains("maximize size limits unreadable")),
        "an unreadable limit set is diagnosed"
    );
}

#[test]
fn maximized_border_hugs_the_padded_target_ring_for_a_constrained_window() {
    let visible = Rect::new(0.0, 0.0, 1920.0, 1080.0);
    let padding = crate::legacy::LayoutPadding {
        top: 4.0,
        bottom: 10.0,
        left: 2.0,
        right: 18.0,
    };
    let target = maximize_target_rect(visible, padding, 6.0);
    let border = crate::legacy::maximized_border_rect(
        visible,
        padding,
        6.0,
        crate::legacy::BACKDROP_MAXIMIZED_BORDER_WIDTH,
    );
    assert_eq!(
        border,
        Rect::new(4.0, 6.0, target.size.width + 8.0, target.size.height + 8.0),
        "the border hugs the padded target area, not the centered constrained window"
    );
    let limits = WindowLimits::from_sizes(None, Some(crate::legacy::Size::new(800.0, 600.0)));
    let constrained = constrained_maximize_target_rect(target, limits).expect("capped window");
    assert!(border.contains_rect(constrained));
}
