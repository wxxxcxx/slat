//! First-entry size evidence and the navigable projection.
//!
//! A pending window keeps its identity and native frame, but reserves no column
//! until at least one native size answer is stable. The navigation projection is
//! also defensive: a legacy/racy member with unresolved first-entry evidence is
//! removed, which removes its column rather than leaving a positional hole.

use bevy::math::IRect;
use bevy::prelude::*;

use super::{MockWindowData, TestHarness, find_window_entity};
use crate::commands::{Action, Direction, Operation};
use crate::ecs::layout::LayoutStrip;
use crate::ecs::params::Windows;
use crate::ecs::{
    Floating, FocusedMarker, NativeWindowSizeRange, RetilePending, RetileWindow,
    WindowDefaultsPending,
};
use crate::events::Event;
use crate::manager::{Size, WindowSizeRange, WindowSizeRangeObservation};
use bevy::ecs::system::RunSystemOnce as _;

fn known(window: &mut MockWindowData) {
    window.native_size_range = Some(WindowSizeRangeObservation::Bounded(WindowSizeRange {
        min: Size::new(100, 0),
        max: Size::new(i32::MAX, i32::MAX),
    }));
}

fn pending(window: &mut MockWindowData) {
    window.native_size_range = None;
}

fn undeclared(window: &mut MockWindowData) {
    window.native_size_range = Some(WindowSizeRangeObservation::Undeclared);
}

fn active_strip(harness: &mut TestHarness) -> LayoutStrip {
    let world = harness.world();
    let mut strips =
        world.query_filtered::<&LayoutStrip, With<crate::ecs::ActiveWorkspaceMarker>>();
    strips.single(world).expect("one active strip").clone()
}

fn focused_ids(harness: &mut TestHarness) -> Vec<i32> {
    let world = harness.world();
    world
        .query_filtered::<&crate::manager::Window, With<FocusedMarker>>()
        .iter(world)
        .map(|window| window.id())
        .collect()
}

fn request_focus(harness: &mut TestHarness, direction: Direction) {
    harness
        .world()
        .write_message(Event::action_requested(Action::Window(Operation::Focus(
            direction,
        ))));
    harness.pump_frames(10);
}

#[test]
fn a_first_pending_window_is_not_a_navigable_column() {
    let mut harness = TestHarness::new()
        .with_window(0, known)
        .with_window(1, pending)
        .with_window(2, known)
        .with_focused_window(0);
    harness.pump_frames(20);

    let pending_entity = find_window_entity(1, harness.world());
    assert!(harness.world().get::<Floating>(pending_entity).is_some());
    assert!(
        harness
            .world()
            .get::<crate::ecs::RetilePending>(pending_entity)
            .is_some(),
        "the deferred first entry is retried without a layout column"
    );
    let strip = active_strip(&mut harness);
    assert_eq!(strip.len(), 2, "the pending window reserves no column");
    assert!(!strip.contains(pending_entity));

    let projected = harness
        .world()
        .run_system_once(move |windows: Windows| windows.navigable_strip(&strip))
        .unwrap();
    assert_eq!(projected.len(), 2);
    assert!(!projected.contains(pending_entity));

    harness.mock_state.take_focus_requests();
    assert_eq!(
        focused_ids(&mut harness).len(),
        1,
        "a pending first entry must not produce a second FocusedMarker"
    );
    request_focus(&mut harness, Direction::East);
    assert_eq!(harness.mock_state.take_focus_requests(), vec![2]);
    assert_eq!(focused_ids(&mut harness), vec![2]);
}

#[test]
fn pending_unknown_entry_recovers_once_when_size_evidence_arrives() {
    let mut harness = TestHarness::new()
        .with_window(0, known)
        .with_focused_window(0);
    harness.pump_frames(20);
    harness = harness.with_window(1, pending);
    harness.pump_frames(10);

    let recovering = find_window_entity(1, harness.world());
    assert!(
        !active_strip(&mut harness).contains(recovering),
        "unknown evidence must keep the first entry outside the strip"
    );
    assert!(
        harness
            .world()
            .get::<crate::ecs::RetilePending>(recovering)
            .is_some()
    );
    // The retile heartbeat must re-arm the same outside-layout state while the
    // native answer is still missing, never rebuild a provisional column.
    harness.pump_frames(70);
    assert!(!active_strip(&mut harness).contains(recovering));
    assert!(
        harness
            .world()
            .get::<WindowDefaultsPending>(recovering)
            .is_none()
    );

    harness.mock_state.take_focus_requests();
    harness.mock_state.update_window(1, known);
    harness.pump_frames(70);
    assert!(
        harness.mock_state.take_focus_requests().is_empty(),
        "automatic entry must not issue a focus request"
    );
    assert_eq!(
        focused_ids(&mut harness).len(),
        1,
        "automatic entry must not create a second FocusedMarker"
    );

    let strip = active_strip(&mut harness);
    assert_eq!(
        strip.len(),
        2,
        "the recovered window contributes one column"
    );
    assert_eq!(
        strip
            .all_windows()
            .into_iter()
            .filter(|entity| *entity == recovering)
            .count(),
        1,
        "retry must not duplicate the window"
    );
    assert!(harness.world().get::<Floating>(recovering).is_none());
    assert!(
        harness
            .world()
            .get::<WindowDefaultsPending>(recovering)
            .is_none()
    );
    assert_eq!(focused_ids(&mut harness).len(), 1, "focus stays singleton");
}

#[test]
fn a_confirmed_window_keeps_its_column_when_evidence_becomes_unknown() {
    let mut harness = TestHarness::new()
        .with_window(0, known)
        .with_window(1, known)
        .with_focused_window(0);
    harness.pump_frames(20);
    let confirmed = find_window_entity(1, harness.world());
    let strip = active_strip(&mut harness);
    assert!(strip.contains(confirmed));

    harness
        .world()
        .entity_mut(confirmed)
        .insert(NativeWindowSizeRange::Unknown);
    harness.pump_frames(5);

    let strip = active_strip(&mut harness);
    assert!(
        strip.contains(confirmed),
        "temporary unknown evidence cannot revoke confirmed membership"
    );
    assert!(
        harness
            .world()
            .get::<WindowDefaultsPending>(confirmed)
            .is_none()
    );
    let projected = harness
        .world()
        .run_system_once(move |windows: Windows| windows.navigable_strip(&strip))
        .unwrap();
    assert!(projected.contains(confirmed));

    harness.mock_state.take_focus_requests();
    request_focus(&mut harness, Direction::East);
    assert_eq!(harness.mock_state.take_focus_requests(), vec![1]);
}

#[test]
fn undeclared_layout_entry_requires_a_positive_frame() {
    let undeclared = NativeWindowSizeRange::Undeclared;
    assert!(!undeclared.confirms_layout_entry(None));
    assert!(!undeclared.confirms_layout_entry(Some(Size::new(0, 500))));
    assert!(!undeclared.confirms_layout_entry(Some(Size::new(500, 0))));
    assert!(!undeclared.confirms_layout_entry(Some(Size::new(-1, 500))));
    assert!(!undeclared.confirms_layout_entry(Some(Size::new(500, -1))));
    assert!(undeclared.confirms_layout_entry(Some(Size::new(1, 1))));

    assert!(!NativeWindowSizeRange::Unknown.confirms_layout_entry(Some(Size::new(500, 500))));
    assert!(NativeWindowSizeRange::KnownUnbounded.confirms_layout_entry(None));
}

#[test]
fn explicit_retile_keeps_a_confirmed_column_when_evidence_becomes_unknown() {
    let mut harness = TestHarness::new()
        .with_window(0, known)
        .with_window(1, known)
        .with_focused_window(0);
    harness.pump_frames(20);
    let confirmed = find_window_entity(1, harness.world());
    let (column, index) = {
        let strip = active_strip(&mut harness);
        (
            strip
                .column_id(confirmed)
                .expect("confirmed column identity"),
            strip.index_of(confirmed).expect("confirmed column index"),
        )
    };

    harness
        .world()
        .entity_mut(confirmed)
        .insert(NativeWindowSizeRange::Unknown);
    harness.world().trigger(RetileWindow(confirmed));
    harness.world().flush();
    harness.pump_frames(5);

    let strip = active_strip(&mut harness);
    assert!(strip.contains(confirmed));
    assert_eq!(
        strip.column_id(confirmed),
        Some(column),
        "a temporary Unknown answer must preserve the existing column identity"
    );
    assert_eq!(
        strip.index_of(confirmed).ok(),
        Some(index),
        "a temporary Unknown answer must not move the confirmed column"
    );
    assert!(
        harness.world().get::<Floating>(confirmed).is_none(),
        "an already-confirmed member must not be sent through Deferred"
    );
    assert!(
        harness.world().get::<RetilePending>(confirmed).is_none(),
        "preserving membership must not arm an automatic re-entry"
    );
}

#[test]
fn undeclared_zero_frame_does_not_form_a_column() {
    let mut harness = TestHarness::new()
        .with_window(0, |window| {
            undeclared(window);
            window.frame = IRect::new(100, 100, 100, 500);
        })
        .with_window(1, |window| {
            undeclared(window);
            window.frame = IRect::new(500, 100, 800, 700);
        });
    harness.pump_frames(30);

    let strip = active_strip(&mut harness);
    let rejected = find_window_entity(0, harness.world());
    assert!(
        !strip.contains(rejected),
        "Undeclared with a zero-width frame must not form a column"
    );
    assert!(
        harness.world().get::<Floating>(rejected).is_some(),
        "the rejected undeclared window stays outside layout"
    );
    assert!(
        harness.world().get::<RetilePending>(rejected).is_some(),
        "the rejected first entry remains retryable"
    );
    let admitted = find_window_entity(1, harness.world());
    assert!(
        strip.contains(admitted),
        "Undeclared with a positive frame is stable first-entry evidence"
    );
    assert!(harness.world().get::<Floating>(admitted).is_none());
}

#[test]
fn navigation_compacts_a_retained_pending_column_without_extra_focus() {
    let mut harness = TestHarness::new()
        .with_window(0, known)
        .with_window(1, known)
        .with_window(2, known)
        .with_focused_window(0);
    harness.pump_frames(20);
    harness = harness.with_window(3, pending);
    harness.pump_frames(10);

    let ghostty = find_window_entity(0, harness.world());
    let orca = find_window_entity(1, harness.world());
    let telegram = find_window_entity(2, harness.world());
    let pending_entity = find_window_entity(3, harness.world());
    {
        let world = harness.world();
        let mut strips =
            world.query_filtered::<&mut LayoutStrip, With<crate::ecs::ActiveWorkspaceMarker>>();
        let mut strip = strips.single_mut(world).expect("one active strip");
        strip.insert_after(orca, pending_entity);
    }

    let projected = {
        let strip = active_strip(&mut harness);
        harness
            .world()
            .run_system_once(move |windows: Windows| windows.navigable_strip(&strip))
            .unwrap()
    };
    assert_eq!(
        projected.all_windows(),
        vec![ghostty, orca, telegram],
        "the blocked member and its emptied column disappear from navigation"
    );
    assert_eq!(projected.right_neighbour(orca, None), Some(telegram));

    harness.mock_state.focus_window(0);
    harness.world().write_message(Event::window_focused(0));
    harness.pump_frames(10);
    harness.mock_state.take_focus_requests();

    request_focus(&mut harness, Direction::East);
    assert_eq!(
        harness.mock_state.take_focus_requests(),
        vec![1],
        "East walks Ghostty to Orca without touching the pending column"
    );
    assert_eq!(focused_ids(&mut harness), vec![1]);

    request_focus(&mut harness, Direction::East);
    assert_eq!(
        harness.mock_state.take_focus_requests(),
        vec![2],
        "the next East skips the pending column and lands on Telegram"
    );
    assert_eq!(focused_ids(&mut harness), vec![2]);

    request_focus(&mut harness, Direction::West);
    assert_eq!(
        harness.mock_state.take_focus_requests(),
        vec![1],
        "West skips the same pending column"
    );
    assert_eq!(focused_ids(&mut harness), vec![1]);
}

#[test]
fn a_floating_rule_never_creates_a_navigable_column() {
    let config = crate::config::Config::try_from(r#"{"windows": {"float": {"floating": true}}}"#)
        .expect("valid floating rule");
    let mut harness = TestHarness::new()
        .with_config(config)
        .with_window(0, known)
        .with_focused_window(0);
    harness.pump_frames(30);

    let entity = find_window_entity(0, harness.world());
    assert!(harness.world().get::<Floating>(entity).is_some());
    assert!(!active_strip(&mut harness).contains(entity));
    let strip = active_strip(&mut harness);
    let projected = harness
        .world()
        .run_system_once(move |windows: Windows| windows.navigable_strip(&strip))
        .unwrap();
    assert_eq!(projected.len(), 0);
}
