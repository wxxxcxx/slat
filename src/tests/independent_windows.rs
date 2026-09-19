use bevy::prelude::*;

use super::*;
use crate::ecs::SpawnWindowTrigger;
use crate::ecs::layout::{Column, LayoutStrip};
use crate::manager::Application;

fn published(harness: &TestHarness, id: i32, published: bool) {
    harness.mock_state.update_window(id, |window| {
        window.published = published;
        window.ordered_out = !published;
        window.visible = published;
    });
}

#[test]
fn startup_background_identities_do_not_become_layout_windows() {
    let mut harness = TestHarness::new();
    harness.pump_frames(10);
    let application = harness
        .world()
        .query_filtered::<Entity, With<Application>>()
        .single(harness.world())
        .unwrap();
    let windows = (0..3)
        .map(|id| {
            harness.mock_state.spawn_window(
                TEST_PROCESS_ID,
                TEST_WORKSPACE_ID,
                id,
                IRect::new(20, 30, 420, 700),
            )
        })
        .collect();
    published(&harness, 0, false);
    published(&harness, 1, false);
    harness.mock_state.focus_window(2);
    harness
        .world()
        .trigger(SpawnWindowTrigger::for_application(application, windows));
    harness.pump_frames(40);
    assert_eq!(harness.mock_state.position_write_attempts(0), 0);
    assert_eq!(harness.mock_state.position_write_attempts(1), 0);
    let strip = harness
        .world()
        .query::<&LayoutStrip>()
        .single(harness.world())
        .unwrap();
    assert_eq!(
        strip.len(),
        1,
        "three native identities must occupy one ordinary column"
    );
    assert!(matches!(strip.get(0), Ok(Column::Single(_))));
    assert_eq!(
        harness
            .world()
            .query::<&Window>()
            .iter(harness.world())
            .count(),
        1
    );
}

#[test]
fn selected_identity_reuses_the_existing_ordinary_window_entity() {
    let mut harness = TestHarness::new().with_windows(1).with_focused_window(0);
    harness.pump_frames(30);
    let original = find_window_entity(0, harness.world());
    let frame = harness.mock_state.actual_window_frame(0).unwrap();
    let next = harness
        .mock_state
        .spawn_window(TEST_PROCESS_ID, TEST_WORKSPACE_ID, 1, frame);
    published(&harness, 0, false);
    harness.mock_state.focus_window(1);
    harness.world().trigger(SpawnWindowTrigger::new(vec![next]));
    harness.pump_frames(80);
    assert_eq!(
        find_window_entity(1, harness.world()),
        original,
        "a change of native control target must not allocate another layout window"
    );
    let strip = harness
        .world()
        .query::<&LayoutStrip>()
        .single(harness.world())
        .unwrap();
    assert_eq!(strip.len(), 1);
    assert!(matches!(strip.get(0), Ok(Column::Single(entity)) if entity == original));
}

#[test]
fn retained_native_owner_follows_selection_without_a_creation_event() {
    let mut harness = TestHarness::new().with_windows(1).with_focused_window(0);
    harness.pump_frames(30);
    let original = find_window_entity(0, harness.world());
    let old_writes = harness.mock_state.position_write_attempts(0);
    harness.mock_state.spawn_window(
        TEST_PROCESS_ID,
        TEST_WORKSPACE_ID,
        1,
        IRect::new(40, 50, 740, 700),
    );
    published(&harness, 0, false);
    harness
        .mock_state
        .update_window(0, |window| window.represented_window_id = Some(1));
    harness.mock_state.focus_window(1);
    harness.pump_frames(80);
    assert_eq!(harness.mock_state.position_write_attempts(0), old_writes);
    assert_eq!(find_window_entity(1, harness.world()), original);
    let strip = harness
        .world()
        .query::<&LayoutStrip>()
        .single(harness.world())
        .unwrap();
    assert_eq!(strip.len(), 1);
    assert!(matches!(strip.get(0), Ok(Column::Single(_))));
}

#[test]
fn native_selection_does_not_raise_other_independent_windows() {
    let mut harness = TestHarness::new().with_windows(2).with_focused_window(0);
    harness.pump_frames(30);
    let original = find_window_entity(0, harness.world());
    let frame = harness.mock_state.actual_window_frame(0).unwrap();
    harness.mock_state.take_raise_requests();
    harness
        .mock_state
        .spawn_window(TEST_PROCESS_ID, TEST_WORKSPACE_ID, 2, frame);
    let mut previous = 0;
    for next in [2, 0, 2, 0] {
        published(&harness, previous, false);
        published(&harness, next, true);
        harness
            .mock_state
            .update_window(previous, |window| window.represented_window_id = Some(next));
        harness
            .mock_state
            .update_window(next, |window| window.represented_window_id = None);
        harness.mock_state.focus_window(next);
        harness
            .world()
            .write_message(crate::events::Event::FocusRevalidationRequested {
                pid: TEST_PROCESS_ID,
                source: crate::events::FocusSource::AccessibilityUiElement,
            });
        harness.pump_frames(80);
        assert_eq!(find_window_entity(next, harness.world()), original);
        assert!(
            harness.mock_state.take_raise_requests().is_empty(),
            "changing a native control target must not raise the independent sibling window"
        );
        previous = next;
    }
}

#[test]
fn detaching_the_selected_root_preserves_the_remaining_window_slot() {
    let mut harness = TestHarness::new().with_windows(1).with_focused_window(0);
    harness.pump_frames(30);
    let original = find_window_entity(0, harness.world());
    let frame = harness.mock_state.actual_window_frame(0).unwrap();
    harness
        .mock_state
        .spawn_window(TEST_PROCESS_ID, TEST_WORKSPACE_ID, 1, frame);
    // Both roots are now independently published. The retained chrome stayed
    // with the original physical window, whose new control target is 1.
    harness
        .mock_state
        .update_window(0, |window| window.represented_window_id = Some(1));
    harness.pump_frames(100);
    assert_eq!(find_window_entity(1, harness.world()), original);
    assert_ne!(find_window_entity(0, harness.world()), original);
    let strip = harness
        .world()
        .query::<&LayoutStrip>()
        .single(harness.world())
        .unwrap();
    assert_eq!(strip.len(), 2);
    assert!(
        strip
            .columns()
            .all(|column| matches!(column, Column::Single(_)))
    );
}

#[test]
fn same_frame_public_windows_are_never_automatically_grouped() {
    let mut harness = TestHarness::new().with_windows(1);
    harness.pump_frames(30);
    let original = find_window_entity(0, harness.world());
    let frame = harness.mock_state.actual_window_frame(0).unwrap();
    let next = harness
        .mock_state
        .spawn_window(TEST_PROCESS_ID, TEST_WORKSPACE_ID, 1, frame);
    harness.mock_state.window_visible(0, false);
    harness.world().trigger(SpawnWindowTrigger::new(vec![next]));
    harness.pump_frames(60);
    assert_ne!(find_window_entity(1, harness.world()), original);
    let strip = harness
        .world()
        .query::<&LayoutStrip>()
        .single(harness.world())
        .unwrap();
    assert_eq!(strip.len(), 2);
    assert!(
        strip
            .columns()
            .all(|column| matches!(column, Column::Single(_)))
    );
}

#[test]
fn closed_window_is_not_rebound_to_a_same_frame_replacement() {
    let mut harness = TestHarness::new().with_windows(1);
    harness.pump_frames(30);
    let original = find_window_entity(0, harness.world());
    let frame = harness.mock_state.actual_window_frame(0).unwrap();
    let next = harness
        .mock_state
        .spawn_window(TEST_PROCESS_ID, TEST_WORKSPACE_ID, 1, frame);
    published(&harness, 0, false);
    harness
        .mock_state
        .omit_window_from_window_server_inventory(0, true);
    harness.world().trigger(SpawnWindowTrigger::new(vec![next]));
    harness.pump_frames(60);
    assert_ne!(find_window_entity(1, harness.world()), original);
}

#[test]
fn simultaneous_public_roots_do_not_guess_a_geometry_replacement() {
    let mut harness = TestHarness::new().with_windows(1);
    harness.pump_frames(30);
    let original = find_window_entity(0, harness.world());
    let frame = harness.mock_state.actual_window_frame(0).unwrap();
    let windows = (1..=2)
        .map(|id| {
            harness
                .mock_state
                .spawn_window(TEST_PROCESS_ID, TEST_WORKSPACE_ID, id, frame)
        })
        .collect();
    published(&harness, 0, false);
    harness.world().trigger(SpawnWindowTrigger::new(windows));
    harness.pump_frames(60);
    assert_ne!(find_window_entity(1, harness.world()), original);
    assert_ne!(find_window_entity(2, harness.world()), original);
    assert_ne!(
        find_window_entity(1, harness.world()),
        find_window_entity(2, harness.world())
    );
}

#[test]
fn incomplete_publication_does_not_rebind_an_existing_window() {
    let mut harness = TestHarness::new().with_windows(1);
    harness.pump_frames(30);
    let original = find_window_entity(0, harness.world());
    let frame = harness.mock_state.actual_window_frame(0).unwrap();
    let next = harness
        .mock_state
        .spawn_window(TEST_PROCESS_ID, TEST_WORKSPACE_ID, 1, frame);
    published(&harness, 0, false);
    harness
        .mock_state
        .update_window(0, |window| window.represented_window_id = Some(1));
    harness
        .mock_state
        .set_application_inventory_complete(TEST_PROCESS_ID, false);
    harness.world().trigger(SpawnWindowTrigger::new(vec![next]));
    harness.pump_frames(60);
    assert_eq!(find_window_entity(0, harness.world()), original);
    assert_ne!(find_window_entity(1, harness.world()), original);
}

#[test]
fn merging_published_windows_never_duplicates_the_control_target() {
    let mut harness = TestHarness::new().with_windows(2);
    harness.pump_frames(30);
    published(&harness, 0, false);
    harness
        .mock_state
        .update_window(0, |window| window.represented_window_id = Some(1));
    harness.pump_frames(100);
    assert_eq!(
        harness
            .world()
            .query::<&Window>()
            .iter(harness.world())
            .filter(|window| window.id() == 1)
            .count(),
        1
    );
    let frame = harness.mock_state.actual_window_frame(1).unwrap();
    assert!(frame.width() > 0);
}

#[test]
fn complete_inventory_recovers_duplicate_slots_without_writing_the_dormant_root() {
    let mut harness = TestHarness::new().with_windows(3).with_focused_window(2);
    harness.pump_frames(30);
    let dormant = find_window_entity(0, harness.world());
    published(&harness, 0, false);
    harness
        .mock_state
        .set_application_inventory_complete(TEST_PROCESS_ID, false);
    harness.pump_frames(30);
    // Finder's desktop used to keep this inventory incomplete indefinitely.
    harness
        .mock_state
        .set_application_inventory_complete(TEST_PROCESS_ID, true);
    harness.pump_frames(60);
    assert!(
        harness
            .world()
            .get::<crate::ecs::reconcile::WindowUnavailable>(dormant)
            .is_some_and(crate::ecs::reconcile::WindowUnavailable::excludes_from_layout_projection)
    );
    let writes = harness.mock_state.frame_write_attempts(0);
    let positions = harness.mock_state.position_write_attempts(0);
    harness.pump_frames(80);
    assert_eq!(harness.mock_state.frame_write_attempts(0), writes);
    assert_eq!(harness.mock_state.position_write_attempts(0), positions);
    let left = harness.mock_state.actual_window_frame(1).unwrap();
    let right = harness.mock_state.actual_window_frame(2).unwrap();
    assert_eq!(right.min.x - left.min.x, TEST_WINDOW_WIDTH);
}

fn tracked_window_ids(harness: &mut TestHarness) -> Vec<crate::platform::WinID> {
    let mut ids = harness
        .world()
        .query::<&Window>()
        .iter(harness.world())
        .map(|window| window.id())
        .collect::<Vec<_>>();
    ids.sort_unstable();
    ids
}

/// A tab switch moves the selection to a different surface while the previous
/// one stays alive at the same rectangle. Once both are published, geometry and
/// publication alone leave two candidates standing; the retained anchor is the
/// only evidence that says which one the tracked window now is.
#[test]
fn identical_geometry_surfaces_are_resolved_by_the_retained_anchor() {
    let mut harness = TestHarness::new().with_windows(1).with_focused_window(0);
    harness.pump_frames(30);
    let original = find_window_entity(0, harness.world());
    let frame = harness.mock_state.actual_window_frame(0).unwrap();
    let selected = harness
        .mock_state
        .spawn_window(TEST_PROCESS_ID, TEST_WORKSPACE_ID, 1, frame);
    let twin = harness
        .mock_state
        .spawn_window(TEST_PROCESS_ID, TEST_WORKSPACE_ID, 2, frame);
    // Two published surfaces share one rectangle: the window that was selected
    // and the one that is now. Neither withdraws the other.
    published(&harness, 0, false);
    published(&harness, 1, true);
    published(&harness, 2, true);
    harness
        .mock_state
        .update_window(0, |window| window.represented_window_id = Some(1));
    harness.mock_state.focus_window(1);
    harness
        .world()
        .trigger(SpawnWindowTrigger::new(vec![selected, twin]));
    harness.pump_frames(80);
    assert_eq!(
        find_window_entity(1, harness.world()),
        original,
        "the anchor must carry the entity to the surface it names"
    );
    assert_eq!(
        tracked_window_ids(&mut harness),
        vec![1, 2],
        "the same-rectangle twin is its own window, never an adopted replacement"
    );
    assert_ne!(find_window_entity(2, harness.world()), original);
    let strip = harness
        .world()
        .query::<&LayoutStrip>()
        .single(harness.world())
        .unwrap();
    assert_eq!(strip.len(), 2);
    assert!(matches!(strip.get(0), Ok(Column::Single(entity)) if entity == original));
}

/// Adding a native tab creates a surface without changing the selection. That
/// surface is parked chrome, not a new layout window.
#[test]
fn an_unpublished_surface_does_not_take_a_column_while_the_anchor_holds() {
    let mut harness = TestHarness::new().with_windows(1).with_focused_window(0);
    harness.pump_frames(30);
    let original = find_window_entity(0, harness.world());
    let frame = harness.mock_state.actual_window_frame(0).unwrap();
    harness
        .mock_state
        .spawn_window(TEST_PROCESS_ID, TEST_WORKSPACE_ID, 1, frame);
    published(&harness, 1, false);
    let added = harness.mock_state.create_window(1);
    harness
        .world()
        .trigger(SpawnWindowTrigger::new(vec![added]));
    harness.pump_frames(60);
    assert_eq!(find_window_entity(0, harness.world()), original);
    assert_eq!(tracked_window_ids(&mut harness), vec![0]);
    assert_eq!(harness.mock_state.position_write_attempts(1), 0);
    let strip = harness
        .world()
        .query::<&LayoutStrip>()
        .single(harness.world())
        .unwrap();
    assert_eq!(strip.len(), 1);
    assert!(matches!(strip.get(0), Ok(Column::Single(entity)) if entity == original));
}

/// The application's own chrome object identifies which window it belongs to,
/// which is stronger than an unpublished-target count and a matching rectangle:
/// here both new surfaces are published at one rectangle, so the publication
/// path cannot choose.
#[test]
fn a_retained_chrome_identity_outranks_ambiguous_publication_evidence() {
    let mut harness = TestHarness::new().with_windows(1).with_focused_window(0);
    harness.pump_frames(30);
    let original = find_window_entity(0, harness.world());
    let frame = harness.mock_state.actual_window_frame(0).unwrap();
    let selected = harness
        .mock_state
        .spawn_window(TEST_PROCESS_ID, TEST_WORKSPACE_ID, 1, frame);
    let twin = harness
        .mock_state
        .spawn_window(TEST_PROCESS_ID, TEST_WORKSPACE_ID, 2, frame);
    // One chrome object for the tracked window and the surface it now presents;
    // the twin carries a different one.
    harness
        .mock_state
        .update_window(0, |window| window.retained_identity = Some(7));
    harness
        .mock_state
        .update_window(1, |window| window.retained_identity = Some(7));
    harness
        .mock_state
        .update_window(2, |window| window.retained_identity = Some(8));
    published(&harness, 0, false);
    published(&harness, 1, true);
    published(&harness, 2, true);
    harness.mock_state.focus_window(1);
    harness
        .world()
        .trigger(SpawnWindowTrigger::new(vec![selected, twin]));
    harness.pump_frames(80);
    assert_eq!(
        find_window_entity(1, harness.world()),
        original,
        "the retained chrome identity names the window, not the rectangle"
    );
    assert_ne!(find_window_entity(2, harness.world()), original);
    assert_eq!(tracked_window_ids(&mut harness), vec![1, 2]);
}

/// A native tab group dies when the application stops showing its tab bar
/// (Finder collapses it at one tab), and the application then presents another of
/// the window's surfaces. The window must keep its slot: the withdrawn publication
/// plus one unique same-rectangle replacement is enough evidence for the entity to
/// follow the new presentation, and no column is added.
///
/// The backend's half of this contract — a destroyed retained object resolves to
/// the window itself instead of an error — is pinned by
/// `only_a_destroyed_retained_object_falls_back_to_the_window_itself`: that decision
/// lives in the platform element, which this mock replaces.
#[test]
fn a_window_whose_retained_chrome_died_keeps_its_slot() {
    let mut harness = TestHarness::new().with_windows(1).with_focused_window(0);
    harness.pump_frames(30);
    let original = find_window_entity(0, harness.world());
    let frame = harness.mock_state.actual_window_frame(0).unwrap();
    let presented = harness
        .mock_state
        .spawn_window(TEST_PROCESS_ID, TEST_WORKSPACE_ID, 1, frame);
    published(&harness, 0, false);
    harness.mock_state.update_window(0, |window| {
        window.retained_identity = None;
        window.represented_window_id = None;
    });
    harness.mock_state.focus_window(1);
    harness
        .world()
        .trigger(SpawnWindowTrigger::new(vec![presented]));
    harness.pump_frames(80);
    assert_eq!(
        find_window_entity(1, harness.world()),
        original,
        "the window keeps its entity when its retained chrome object dies"
    );
    let strip = harness
        .world()
        .query::<&LayoutStrip>()
        .single(harness.world())
        .unwrap();
    assert_eq!(
        strip.len(),
        1,
        "collapsing the tab bar must not add a column"
    );
}
