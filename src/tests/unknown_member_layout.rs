//! Native size evidence that never becomes a usable bound.
//!
//! Three different answers must stay three different answers (ADR 0032):
//!
//! * `Unknown` — no usable read was accepted yet. The window keeps its own frame
//!   and the column publishes nothing, so nothing may assume it is unbounded.
//! * `Undeclared` — the `WindowServer` says the window declares no constraint
//!   package. It is an answer and it can last forever, so the column pins its slot
//!   to the size the window already presents instead of resizing it on a guess.
//! * `Known` — a real interval. Missing, malformed or failed reads never revoke it.
//!
//! These tests also pin the one mistaken reading this area invited: an observed
//! frame's *origin* is not its width.

use bevy::prelude::*;

use crate::ecs::layout::{
    LayoutStrip, WidthConstraint, WidthIntent, pinned_width_constraint, project_column_width,
};
use crate::ecs::{
    DesiredWindowFrame, NativeWindowSizeRange, ObservedWindowFrame, Position, PresentedWindowFrame,
};
use crate::manager::{Size, WindowSizeRange, WindowSizeRangeObservation};

use super::*;

fn range(min_width: i32, max_width: i32) -> WindowSizeRange {
    WindowSizeRange {
        min: Size::new(min_width, 0),
        max: Size::new(max_width, i32::MAX),
    }
}

fn bounded(min_width: i32, max_width: i32) -> WindowSizeRangeObservation {
    WindowSizeRangeObservation::Bounded(range(min_width, max_width))
}

fn frame_of(harness: &mut TestHarness, window_id: crate::platform::WinID) -> Option<IRect> {
    let entity = find_window_entity(window_id, harness.world());
    harness
        .world()
        .get::<DesiredWindowFrame>(entity)
        .map(|frame| frame.0)
}

fn native_range_of(
    harness: &mut TestHarness,
    window_id: crate::platform::WinID,
) -> Option<NativeWindowSizeRange> {
    let entity = find_window_entity(window_id, harness.world());
    harness
        .world()
        .get::<NativeWindowSizeRange>(entity)
        .copied()
}

fn known(window: &mut MockWindowData) {
    window.native_size_range = Some(bounded(100, i32::MAX));
}

/// Two ready columns of 400 points, settled, on the 1024-wide test display.
fn two_ready_columns() -> TestHarness {
    let mut harness = TestHarness::new()
        .with_window(0, known)
        .with_window(1, known);
    harness.pump_frames(20);
    harness
}

#[test]
fn a_blocked_column_anchors_later_columns_by_observed_width_not_origin() {
    let mut world = World::new();
    let entities = world.spawn_batch(vec![(), (), ()]).collect::<Vec<Entity>>();
    let mut strip = LayoutStrip::default();
    for entity in &entities {
        strip.append(*entity);
    }
    for (entity, width) in entities.iter().zip([400, 500, 300]) {
        let id = strip.column_id(*entity).expect("column");
        strip
            .set_width_intent(id, WidthIntent::Absolute(f64::from(width)))
            .unwrap();
    }
    // The middle column's intent cannot be projected; its window is observed far
    // from its own slot, and it is 500 points wide there.
    let blocked = entities[1];
    let blocked_column = strip.column_id(blocked).unwrap();
    strip
        .set_column_constraints(blocked_column, vec![WidthConstraint::Unsupported])
        .unwrap();
    let authored = |entity: Entity| {
        Some(match entity {
            _ if entity == entities[0] => IRect::new(0, 20, 400, 768),
            _ if entity == entities[1] => IRect::new(0, 20, 500, 768),
            _ => IRect::new(900, 20, 1200, 768),
        })
    };
    let observed = |entity: Entity| {
        Some(match entity {
            _ if entity == entities[0] => IRect::new(0, 20, 400, 768),
            // A far-away origin with a 500-point width: using the origin as a
            // width would put the next column at 400 + 2500.
            _ if entity == entities[1] => IRect::new(2500, 20, 3000, 768),
            _ => IRect::new(3000, 20, 3300, 768),
        })
    };

    let anchors = strip
        .column_positions_with_observed(&authored, &observed, None)
        .map(|placement| (placement.content_left, placement.content_width))
        .collect::<Vec<_>>();

    assert_eq!(
        anchors,
        vec![(0, 400), (400, 500), (900, 300)],
        "a blocked column anchors later columns from its observed width; its \
         observed origin is a position and must never become a width"
    );
    let projected = strip
        .relative_positions_with_observed(768, &authored, &observed)
        .collect::<Vec<_>>();
    assert!(
        projected.iter().all(|(entity, _)| *entity != blocked),
        "the blocked column publishes no frame of its own"
    );
    let last = projected
        .iter()
        .find(|(entity, _)| *entity == entities[2])
        .map(|(_, frame)| *frame)
        .expect("the third column still projects");
    assert_eq!(
        last.min.x, 900,
        "the third column keeps the anchored slot instead of sliding onto the \
         blocked window's observed origin"
    );
}

#[test]
fn a_new_unknown_window_keeps_its_frame_without_reserving_a_column() {
    let mut harness = TestHarness::new()
        .with_window(0, known)
        .with_window(1, known)
        .with_focused_window(0);
    harness.pump_frames(20);
    let first_before = frame_of(&mut harness, 0).expect("first column target");
    let second_before = frame_of(&mut harness, 1).expect("second column target");
    assert_eq!(
        second_before.min.x,
        first_before.min.x + first_before.width()
    );

    // macOS hands the new window a cascaded frame far from any slot, and its
    // size-constraint record is missing: identity remains, but no column is
    // admitted until stable evidence arrives.
    harness = harness.with_window(2, |window| {
        window.native_size_range = None;
    });
    harness
        .mock_state
        .os_set_window_frame_silently(2, IRect::new(5000, 0, 5400, 1000));
    harness.pump_frames(20);

    assert_eq!(
        native_range_of(&mut harness, 2),
        Some(NativeWindowSizeRange::Unknown),
        "a missing record keeps the evidence unknown, never unbounded"
    );
    assert_eq!(
        frame_of(&mut harness, 0),
        Some(first_before),
        "the first ready column must not move"
    );
    assert_eq!(
        frame_of(&mut harness, 1),
        Some(second_before),
        "the second ready column must not move"
    );
    let unknown_frame = frame_of(&mut harness, 2).expect("the pending window keeps a frame");
    assert_eq!(
        unknown_frame,
        IRect::new(5000, 0, 5400, 1000),
        "a pending window is held at its own frame instead of a guessed slot"
    );
    assert!(
        harness.mock_state.requested_frame_series(2).is_empty(),
        "unknown evidence must not authorize a native geometry write"
    );
    let entity = find_window_entity(2, harness.world());
    let world = harness.world();
    assert!(world.get::<crate::ecs::Floating>(entity).is_some());
    assert!(
        world.get::<crate::ecs::RetilePending>(entity).is_some(),
        "the pending first entry is retried without a layout column"
    );
    let mut strips = world.query::<&LayoutStrip>();
    let strip = strips
        .iter(world)
        .find(|strip| strip.id() == TEST_WORKSPACE_ID)
        .expect("the active strip");
    assert_eq!(strip.len(), 2, "the pending window reserves no column");
    assert!(!strip.contains(entity));
}

#[test]
fn unknown_evidence_that_becomes_known_enters_the_tiled_slot_once() {
    let mut harness = TestHarness::new()
        .with_window(0, known)
        .with_window(1, known)
        .with_focused_window(0);
    harness.pump_frames(20);
    let first_before = frame_of(&mut harness, 0).expect("first column target");
    let second_before = frame_of(&mut harness, 1).expect("second column target");
    harness = harness.with_window(2, |window| {
        window.native_size_range = None;
    });
    harness
        .mock_state
        .os_set_window_frame_silently(2, IRect::new(5000, 0, 5400, 1000));
    harness.pump_frames(20);

    // The WindowServer answer finally arrives. The defaults retry admits the
    // window through the ordinary arrival path, exactly once.
    harness.mock_state.update_window(2, known);
    harness.pump_frames(70);

    let recovered = frame_of(&mut harness, 2).expect("the recovered column projects");
    assert_eq!(
        recovered.min.x,
        first_before.width(),
        "recovery uses the ordinary arrival anchor after the previously focused column"
    );
    assert_eq!(
        recovered.width(),
        TEST_WINDOW_WIDTH,
        "a known interval lets the column use its slot width"
    );
    assert_eq!(frame_of(&mut harness, 0), Some(first_before));
    assert_eq!(
        frame_of(&mut harness, 1).map(|frame| frame.min.x),
        Some(second_before.width() * 2),
        "the confirmed second column reflows exactly once behind the recovered arrival"
    );
    let entity = find_window_entity(2, harness.world());
    let world = harness.world();
    assert!(world.get::<crate::ecs::Floating>(entity).is_none());
    let mut strips = world.query::<&LayoutStrip>();
    let owners = strips
        .iter(world)
        .filter(|strip| strip.contains(entity))
        .count();
    assert_eq!(owners, 1, "recovery must not duplicate strip membership");
}

#[test]
fn an_undeclared_record_places_the_window_at_its_column_without_resizing_it() {
    let mut harness = two_ready_columns();
    let first_before = frame_of(&mut harness, 0).expect("first column target");
    let second_before = frame_of(&mut harness, 1).expect("second column target");

    let mut harness = harness.with_window(2, |window| {
        window.native_size_range = Some(WindowSizeRangeObservation::Undeclared);
    });
    harness
        .mock_state
        .os_set_window_frame_silently(2, IRect::new(5000, 0, 5300, 700));
    harness.pump_frames(20);

    assert_eq!(
        native_range_of(&mut harness, 2),
        Some(NativeWindowSizeRange::Undeclared),
        "the WindowServer's all-zero record is its own answer, not unknown"
    );
    let placed = frame_of(&mut harness, 2).expect("an undeclared column still has a slot");
    assert_eq!(
        placed.min.x,
        second_before.min.x + second_before.width(),
        "the undeclared column takes the next slot instead of overlapping a neighbour"
    );
    assert_eq!(
        placed.width(),
        300,
        "the slot reproduces the window's own width: an undeclared record states \
         no bound, so the column may not resize the window"
    );
    assert_eq!(
        placed.height(),
        700,
        "the vertical slot is pinned to the window's own height for the same reason"
    );
    let actual = harness
        .mock_state
        .actual_window_frame(2)
        .expect("native frame");
    assert_eq!(
        (actual.width(), actual.height()),
        (300, 700),
        "committing the slot is a reposition, never a resize"
    );
    assert_eq!(harness.mock_state.resize_write_attempts(2), 0);
    assert_eq!(frame_of(&mut harness, 0), Some(first_before));
    assert_eq!(frame_of(&mut harness, 1), Some(second_before));
}

#[test]
fn a_pinned_slot_is_the_window_own_width_and_never_a_bound() {
    assert_eq!(
        pinned_width_constraint(1262),
        Some(WidthConstraint::Pinned(1262.0))
    );
    assert_eq!(
        pinned_width_constraint(0),
        None,
        "an unusable observed size leaves the constraint unsupported"
    );
    let pinned = pinned_width_constraint(1262).unwrap();
    // A column that states no width of its own keeps the size the window already
    // presents: the placeholder fills the gap and the inherited intent is
    // untouched.
    let inherited = project_column_width(
        WidthIntent::InheritConfig,
        WidthIntent::Absolute(458.0),
        Some(1912),
        [pinned],
    )
    .expect("a pinned placeholder still projects");
    assert_eq!(
        inherited.slot, 1262,
        "with nothing stated, the placeholder is the only width available"
    );
    assert!(inherited.constrained);

    // A width the column states for itself replaces the placeholder. That is what
    // makes `alt+minus` / `alt+equal` reach a window that declares no package
    // (ADR 0057); a declared native interval still has the last word.
    let stated = project_column_width(
        WidthIntent::Absolute(458.0),
        WidthIntent::Absolute(458.0),
        Some(1912),
        [pinned],
    )
    .expect("a stated width still projects through the placeholder");
    assert_eq!(
        stated.slot, 458,
        "the stated width replaces the placeholder, and the intent is untouched"
    );
    assert!(!stated.constrained);
}

#[test]
fn unknown_tail_windows_do_not_disturb_columns_that_already_fit() {
    let mut harness = TestHarness::new();
    for id in 0..5 {
        harness = harness.with_window(id, known);
    }
    harness = harness.with_focused_window(0);
    harness.pump_frames(20);
    let before = (0..5)
        .map(|id| frame_of(&mut harness, id).expect("settled column target"))
        .collect::<Vec<_>>();
    let anchors_before = column_anchors(&mut harness);
    assert_eq!(anchors_before.len(), 5);

    for id in 5..7 {
        harness = harness.with_window(id, |window| {
            window.native_size_range = None;
        });
        harness
            .mock_state
            .os_set_window_frame_silently(id, IRect::new(1700, 0, 2100, 1000));
    }
    harness.pump_frames(40);

    let after = (0..5)
        .map(|id| frame_of(&mut harness, id).expect("settled column target"))
        .collect::<Vec<_>>();
    assert_eq!(
        before, after,
        "unknown tail windows cannot shift ready columns"
    );
    assert_eq!(
        column_anchors(&mut harness),
        anchors_before,
        "they reserve no anchor or positional hole either"
    );
    for id in 5..7 {
        assert_eq!(
            frame_of(&mut harness, id),
            Some(IRect::new(1700, 0, 2100, 1000)),
            "pending window {id} keeps its own frame"
        );
    }
}

fn column_anchors(harness: &mut TestHarness) -> Vec<(i32, i32)> {
    let world = harness.world();
    let mut strips = world.query::<&LayoutStrip>();
    let strip = strips
        .iter(world)
        .find(|strip| strip.len() >= 5)
        .expect("the strip");
    let frames = |entity: Entity| {
        world
            .get::<DesiredWindowFrame>(entity)
            .map(|frame| frame.0)
            .or_else(|| {
                world
                    .get::<ObservedWindowFrame>(entity)
                    .map(|frame| frame.0)
            })
    };
    strip
        .column_positions_with_observed(&frames, &frames, None)
        .map(|placement| (placement.content_left, placement.content_width))
        .collect::<Vec<_>>()
}

#[test]
fn a_missing_or_malformed_refresh_never_revokes_a_known_range() {
    let mut harness = TestHarness::new().with_window(0, known);
    harness.pump_frames(20);
    assert_eq!(
        native_range_of(&mut harness, 0),
        Some(NativeWindowSizeRange::Known(range(100, i32::MAX)))
    );

    // The record disappears from the WindowServer answer for a while.
    harness
        .mock_state
        .update_window(0, |window| window.native_size_range = None);
    harness.pump_frames(41);
    assert_eq!(
        native_range_of(&mut harness, 0),
        Some(NativeWindowSizeRange::Known(range(100, i32::MAX))),
        "a missing record is not an answer and cannot revoke a known interval"
    );

    // A malformed record is not an answer either.
    harness.mock_state.update_window(0, |window| {
        window.native_size_range = Some(WindowSizeRangeObservation::Unusable);
    });
    harness.pump_frames(41);
    assert_eq!(
        native_range_of(&mut harness, 0),
        Some(NativeWindowSizeRange::Known(range(100, i32::MAX))),
        "a malformed record is not an answer and cannot revoke a known interval"
    );

    // The record comes back. The window is still tiled and unchanged.
    harness.mock_state.update_window(0, known);
    harness.pump_frames(41);
    assert_eq!(
        native_range_of(&mut harness, 0),
        Some(NativeWindowSizeRange::Known(range(100, i32::MAX)))
    );
}

#[test]
fn a_stuck_native_record_is_classified_instead_of_retried_silently() {
    let mut harness = TestHarness::new().with_window(0, |window| {
        window.native_size_range = Some(WindowSizeRangeObservation::Undeclared);
    });
    harness.pump_frames(20);
    assert_eq!(
        native_range_of(&mut harness, 0),
        Some(NativeWindowSizeRange::Undeclared)
    );

    // A record that vanishes is a gap, and the ledger counts it so a stuck
    // window is diagnosable rather than silently retried forever.
    harness
        .mock_state
        .update_window(0, |window| window.native_size_range = None);
    harness.pump_frames(41);
    let gap = harness
        .world()
        .resource::<crate::ecs::layout::NativeSizeEvidenceLedger>()
        .gap(0);
    let (kind, refreshes) = gap.expect("the refresh records why there is no answer");
    assert!(
        refreshes >= 2,
        "the gap must be counted per refresh, saw {refreshes}"
    );
    assert!(
        !matches!(kind, crate::ecs::layout::NativeSizeGap::QueryFailed),
        "a missing record is not a failed query"
    );
}

#[test]
fn a_ready_window_keeps_its_frame_and_its_position_while_a_column_is_pending() {
    let mut harness = two_ready_columns();
    let entity = find_window_entity(1, harness.world());
    let presented = harness
        .world()
        .get::<PresentedWindowFrame>(entity)
        .map(|frame| frame.0);
    let position = harness.world().get::<Position>(entity).map(|value| value.0);
    harness = harness.with_window(2, |window| {
        window.native_size_range = None;
    });
    harness.pump_frames(20);
    assert_eq!(
        harness
            .world()
            .get::<PresentedWindowFrame>(entity)
            .map(|frame| frame.0),
        presented,
        "a pending sibling column must not disturb a settled presentation"
    );
    assert_eq!(
        harness.world().get::<Position>(entity).map(|value| value.0),
        position
    );
}

#[test]
fn a_pending_column_whose_observed_frame_is_gone_anchors_nothing() {
    let mut harness = two_ready_columns();
    let second_before = frame_of(&mut harness, 1).expect("second column target");
    harness = harness.with_window(2, |window| {
        window.native_size_range = None;
    });
    harness.pump_frames(1);
    let pending = find_window_entity(2, harness.world());
    // No trusted observation arrives for the pending column: the frame read
    // keeps failing, so reconcile withdraws the anchor it was seeded with.
    harness.mock_state.fail_frame_updates(2, 10_000);
    harness.pump_frames(5);
    assert!(
        harness
            .world()
            .get::<ObservedWindowFrame>(pending)
            .is_some(),
        "the pending first arrival retains its own native frame"
    );
    let withheld = {
        let world = harness.world();
        let mut strips = world.query::<&LayoutStrip>();
        let strip = strips
            .iter(world)
            .find(|strip| strip.id() == TEST_WORKSPACE_ID)
            .expect("the active strip");
        assert_eq!(
            strip.len(),
            2,
            "a pending first entry reserves no column to withhold"
        );
        strip
            .projection_withheld_members(
                &|entity| {
                    world
                        .get::<Position>(entity)
                        .zip(world.get::<crate::ecs::Bounds>(entity))
                        .and_then(|(position, bounds)| {
                            crate::ecs::window_frame::checked_window_frame(position.0, bounds.0)
                        })
                },
                &|entity| {
                    world
                        .get::<ObservedWindowFrame>(entity)
                        .map(|frame| frame.0)
                },
            )
            .len()
    };
    assert_eq!(
        withheld, 0,
        "the pending window is outside layout, so no published column is withheld"
    );
    assert_eq!(
        frame_of(&mut harness, 1),
        Some(second_before),
        "a ready column before the withheld one keeps its slot"
    );
}
