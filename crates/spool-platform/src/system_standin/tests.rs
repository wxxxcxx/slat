use super::helpers::{
    badge_owner_pid, child_visibility, configure_effect_layer, resized_child_frames,
};
use super::types::{FlightGenerations, SNAPSHOT_IMAGE_SCALING};
use crate::proxy::PROXY_ANIMATION_BEHAVIOR;
use objc2_app_kit::{NSImageScaling, NSWindowAnimationBehavior};
use objc2_foundation::{NSPoint, NSRect, NSSize};
use objc2_quartz_core::CALayer;
use spool_domain::{
    ProcessId, ReadError, StandInContent, StandInPresentationSpec, WindowId, WindowScreenshot,
};

fn assert_rect(actual: NSRect, expected: NSRect) {
    assert_rect_close(actual, expected, f64::EPSILON);
}

fn assert_rect_close(actual: NSRect, expected: NSRect, tolerance: f64) {
    assert!((actual.origin.x - expected.origin.x).abs() < tolerance);
    assert!((actual.origin.y - expected.origin.y).abs() < tolerance);
    assert!((actual.size.width - expected.size.width).abs() < tolerance);
    assert!((actual.size.height - expected.size.height).abs() < tolerance);
}

#[test]
fn resized_standin_children_fill_new_content_bounds_without_new_snapshot() {
    let presentation = StandInPresentationSpec::default();
    let initial_bounds = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(320.0, 180.0));
    let (initial_snapshot, _) = resized_child_frames(initial_bounds, presentation);
    assert_rect(
        initial_snapshot,
        NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(320.0, 180.0)),
    );

    let resized_bounds = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(800.0, 200.0));
    let (resized_snapshot, _) = resized_child_frames(resized_bounds, presentation);
    assert_rect(
        resized_snapshot,
        NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(800.0, 200.0)),
    );
    assert_ne!(resized_snapshot.size.width, initial_snapshot.size.width);
}

#[test]
fn standin_snapshot_layer_fills_and_stretches_the_container_at_any_size() {
    // Product spec: the snapshot is stretched across the stand-in bounds
    // rather than letterboxed, at every container size. The capture side
    // keeps the picture at the container aspect so the stretch stays
    // visually proportional.
    assert_eq!(
        SNAPSHOT_IMAGE_SCALING,
        NSImageScaling::ScaleAxesIndependently
    );
    let presentation = StandInPresentationSpec::default();
    for (width, height) in [(320.0, 180.0), (640.0, 360.0), (800.0, 200.0)] {
        let bounds = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(width, height));
        let (snapshot, _) = resized_child_frames(bounds, presentation);
        assert_rect(snapshot, bounds);
        assert_eq!(snapshot.size.width, width);
        assert_eq!(snapshot.size.height, height);
    }
}

#[test]
fn tall_snapshot_stretches_across_a_short_wide_standin_instead_of_fitting() {
    // Owner-decided presentation: a tall portrait capture (Telegram parks
    // at 380x589 points) shown in a short, wide stand-in rect is stretched
    // to fill the whole rect — it is never aspect-fit (which would leave
    // side bars) and never cropped. Only `ScaleAxesIndependently` does
    // this, and the image view covers exactly the bounds regardless of the
    // image's own aspect.
    assert_eq!(
        SNAPSHOT_IMAGE_SCALING,
        NSImageScaling::ScaleAxesIndependently
    );
    assert_ne!(
        SNAPSHOT_IMAGE_SCALING,
        NSImageScaling::ScaleProportionallyUpOrDown
    );
    let presentation = StandInPresentationSpec::default();
    let tall_snapshot_points = NSSize::new(380.0, 589.0);
    let short_wide_bounds = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(320.0, 120.0));
    let (snapshot, _) = resized_child_frames(short_wide_bounds, presentation);
    assert_rect(snapshot, short_wide_bounds);
    let width_scale = snapshot.size.width / tall_snapshot_points.width;
    let height_scale = snapshot.size.height / tall_snapshot_points.height;
    assert!(
        (width_scale - height_scale).abs() > 0.5,
        "the stand-in must not fit proportionally ({width_scale} vs {height_scale})"
    );
}

#[test]
fn standin_badge_centers_a_capped_icon_on_a_large_container() {
    let bounds = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(320.0, 180.0));
    let (_, badge) = resized_child_frames(bounds, StandInPresentationSpec::default());

    assert_rect(
        badge,
        NSRect::new(NSPoint::new(136.0, 66.0), NSSize::new(48.0, 48.0)),
    );
}

#[test]
fn standin_badge_scales_with_the_container_short_side_and_stays_centered() {
    let presentation = StandInPresentationSpec::default();
    let small = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(120.0, 100.0));
    let (_, small_badge) = resized_child_frames(small, presentation);
    assert_rect_close(
        small_badge,
        NSRect::new(NSPoint::new(40.0, 30.0), NSSize::new(40.0, 40.0)),
        1e-9,
    );

    let wide = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(800.0, 200.0));
    let (_, wide_badge) = resized_child_frames(wide, presentation);
    assert_rect(
        wide_badge,
        NSRect::new(NSPoint::new(376.0, 76.0), NSSize::new(48.0, 48.0)),
    );
}

#[test]
fn standin_badge_stays_visible_before_and_after_a_snapshot_arrives() {
    let without_snapshot = child_visibility(&StandInContent::Snapshot(None));
    let with_snapshot = child_visibility(&StandInContent::Snapshot(Some(WindowScreenshot {
        data: vec![0],
        pixel_width: 1,
        pixel_height: 1,
    })));

    assert!(!without_snapshot.icon_hidden);
    assert!(!with_snapshot.icon_hidden);
    assert!(!without_snapshot.snapshot_hidden);
    assert!(!with_snapshot.snapshot_hidden);
}

#[test]
fn effect_layer_keeps_clip_and_corner_radius_after_resize() {
    let layer = CALayer::new();
    configure_effect_layer(&layer, 10.0);
    layer.setFrame(NSRect::new(
        NSPoint::new(0.0, 0.0),
        NSSize::new(800.0, 200.0),
    ));

    assert!(layer.masksToBounds());
    assert!((layer.cornerRadius() - 10.0).abs() < f64::EPSILON);
}

#[test]
fn badge_owner_pid_prefers_the_accessibility_snapshot() {
    let owner = badge_owner_pid(
        WindowId(7),
        |window| {
            assert_eq!(window, WindowId(7));
            Ok(Some(ProcessId(42)))
        },
        |_| panic!("the WindowServer fallback must not run when AX resolved the owner"),
    );

    assert_eq!(owner, Some(ProcessId(42)));
}

#[test]
fn badge_owner_pid_falls_back_to_the_window_server_when_ax_is_invalidated() {
    let owner = badge_owner_pid(
        WindowId(7),
        |_| {
            Err(ReadError::Unavailable(
                "AX window snapshot was invalidated".into(),
            ))
        },
        |window| {
            assert_eq!(window, WindowId(7));
            Ok(Some(ProcessId(42)))
        },
    );

    assert_eq!(owner, Some(ProcessId(42)));
}

#[test]
fn badge_owner_pid_treats_kernel_pid_zero_as_unresolved() {
    // The old code turned an unavailable AX read into pid 0 and asked
    // NSRunningApplication for it, which never resolves. PID 0 must count as
    // "no owner" so the WindowServer fallback is still consulted.
    let owner = badge_owner_pid(
        WindowId(7),
        |_| Ok(Some(ProcessId(0))),
        |_| Ok(Some(ProcessId(42))),
    );

    assert_eq!(owner, Some(ProcessId(42)));
}

#[test]
fn badge_owner_pid_is_none_when_neither_source_names_a_process() {
    let owner = badge_owner_pid(
        WindowId(7),
        |_| Ok(None),
        |_| Err(ReadError::Unavailable("CoreGraphics window list".into())),
    );

    assert_eq!(owner, None);
}

#[test]
fn standin_collection_behavior_binds_to_single_space_without_all_spaces() {
    let behavior = super::super::presentation::behavior(
        StandInPresentationSpec::default().collection_behavior,
    );
    assert!(behavior.contains(objc2_app_kit::NSWindowCollectionBehavior::Transient));
    assert!(behavior.contains(objc2_app_kit::NSWindowCollectionBehavior::IgnoresCycle));
    assert!(!behavior.contains(objc2_app_kit::NSWindowCollectionBehavior::CanJoinAllSpaces));
}

#[test]
fn standin_windows_select_the_explicit_no_animation_behavior() {
    assert_eq!(PROXY_ANIMATION_BEHAVIOR, NSWindowAnimationBehavior::None);
    assert_ne!(PROXY_ANIMATION_BEHAVIOR, NSWindowAnimationBehavior::Default);
}

#[test]
fn flight_generations_mark_a_canceled_flights_completion_stale() {
    let mut generations = FlightGenerations::default();
    assert_eq!(generations.begin_flight(WindowId(1)), 1);
    // The first (current) completion settles; a repeat is stale.
    assert!(generations.settle_if_current(WindowId(1), 1));
    assert!(!generations.settle_if_current(WindowId(1), 1));
    generations.cancel_flight(WindowId(1));
    // The canceled flight's completion (generation 1) must not match.
    assert!(!generations.settle_if_current(WindowId(1), 1));
}

#[test]
fn flight_generations_increment_across_cancel_reanimate_cycles() {
    let mut generations = FlightGenerations::default();
    assert_eq!(generations.begin_flight(WindowId(1)), 1);
    generations.cancel_flight(WindowId(1));
    // Review M1: the counter must NOT re-seed at 1 — resetting let a
    // canceled flight's stale completion alias the next flight's
    // generation and the drain delivered it mid-flight.
    assert_eq!(generations.begin_flight(WindowId(1)), 2);
    assert!(!generations.settle_if_current(WindowId(1), 1));
    assert!(generations.settle_if_current(WindowId(1), 2));
    assert!(
        !generations.settle_if_current(WindowId(1), 2),
        "one settle per flight"
    );
    // Repeat cancel→animate: generations keep growing, stale
    // completions from every earlier flight stay filtered.
    generations.cancel_flight(WindowId(1));
    assert_eq!(generations.begin_flight(WindowId(1)), 3);
    assert!(!generations.settle_if_current(WindowId(1), 1));
    assert!(!generations.settle_if_current(WindowId(1), 2));
    assert!(generations.settle_if_current(WindowId(1), 3));
    // Cancellation of one stand-in leaves another's flight intact.
    assert_eq!(generations.begin_flight(WindowId(2)), 1);
    generations.cancel_flight(WindowId(1));
    assert!(generations.settle_if_current(WindowId(2), 1));
}
