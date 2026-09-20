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

fn handover(harness: &mut TestHarness, left: i32, joined: i32) {
    harness
        .world()
        .write_message(crate::events::Event::SpaceHandover {
            left,
            joined,
            space_id: TEST_WORKSPACE_ID,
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
fn space_handover_reuses_the_existing_ordinary_window_entity() {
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
    handover(&mut harness, 0, 1);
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
fn chrome_owner_without_handover_does_not_rebind_identity() {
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
    assert_ne!(find_window_entity(1, harness.world()), original);
    let strip = harness
        .world()
        .query::<&LayoutStrip>()
        .single(harness.world())
        .unwrap();
    assert_eq!(strip.len(), 2);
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
        handover(&mut harness, previous, next);
        harness.pump_frames(80);
        assert_eq!(find_window_entity(next, harness.world()), original);
        let raised = harness.mock_state.take_raise_requests();
        assert!(
            raised.is_empty(),
            "switch {previous}->{next} raised {raised:?}; source {:?}; sibling {:?}; initial {frame:?}",
            harness.mock_state.actual_window_frame(next),
            harness.mock_state.actual_window_frame(1)
        );
        previous = next;
    }
}

#[test]
fn published_roots_without_handover_keep_separate_identities() {
    let mut harness = TestHarness::new().with_windows(1).with_focused_window(0);
    harness.pump_frames(30);
    let original = find_window_entity(0, harness.world());
    let frame = harness.mock_state.actual_window_frame(0).unwrap();
    harness
        .mock_state
        .spawn_window(TEST_PROCESS_ID, TEST_WORKSPACE_ID, 1, frame);
    // Both roots are published. A chrome owner is not continuity evidence.
    harness
        .mock_state
        .update_window(0, |window| window.represented_window_id = Some(1));
    harness.pump_frames(100);
    assert_ne!(find_window_entity(1, harness.world()), original);
    assert_eq!(find_window_entity(0, harness.world()), original);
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

/// The handover, not chrome or geometry, identifies the correct successor.
#[test]
fn handover_names_the_successor_among_identical_geometry_surfaces() {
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
    handover(&mut harness, 0, 1);
    harness.pump_frames(80);
    assert_eq!(
        find_window_entity(1, harness.world()),
        original,
        "the handover must carry the entity to the surface it names"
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

/// Even a unique withdrawn root and identical physical rectangle cannot bind
/// two native targets without a Space handover.
#[test]
fn unique_withdrawal_and_same_geometry_are_not_identity_evidence() {
    let mut harness = TestHarness::new().with_windows(1);
    harness.pump_frames(30);
    let original = find_window_entity(0, harness.world());
    let frame = harness.mock_state.actual_window_frame(0).unwrap();
    let candidate = harness
        .mock_state
        .spawn_window(TEST_PROCESS_ID, TEST_WORKSPACE_ID, 1, frame);
    published(&harness, 0, false);
    harness
        .world()
        .trigger(SpawnWindowTrigger::new(vec![candidate]));
    harness.pump_frames(80);
    assert_ne!(find_window_entity(1, harness.world()), original);
    assert_eq!(find_window_entity(0, harness.world()), original);
}

/// A lost chrome object does not authorize a new identity relation. Only the
/// event below permits the replacement.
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
        window.represented_window_id = None;
    });
    harness.mock_state.focus_window(1);
    harness
        .world()
        .trigger(SpawnWindowTrigger::new(vec![presented]));
    handover(&mut harness, 0, 1);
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

/// The operator's reproduction: collapse the tab bar to one tab (the application
/// destroys the `AXTabGroup` it handed out) and then add a tab again, so a new
/// surface appears while the outgoing one is **still presented**.
///
/// This is the case neither retained chrome nor the withdrawn-publication
/// bootstrap can cover: the chrome object is already dead, and Ghostty keeps the
/// outgoing surface in the presentation list. What identifies the successor is
/// the `SpaceWindowCreated`/`SpaceWindowDestroyed` pair the `WindowServer` reports
/// for the substitution — measured on Ghostty 2026-09-19, ≈40µs apart on one
/// Space (see `docs/research/space-handover-signal-2026-09-19.md`).
#[test]
fn a_tab_bar_destroyed_then_rebuilt_does_not_add_a_column() {
    let mut harness = TestHarness::new().with_windows(1).with_focused_window(0);
    harness.pump_frames(30);
    let original = find_window_entity(0, harness.world());
    let frame = harness.mock_state.actual_window_frame(0).unwrap();

    // Collapse to a single tab: the application destroys the chrome object it
    // handed out, so there is no retained identity to match on any more.
    harness.mock_state.update_window(0, |window| {
        window.represented_window_id = None;
    });

    // Add a tab. The application reports the new surface through AX first and
    // the WindowServer reports the substitution afterwards — measured on Ghostty
    // 2026-09-19, 42ms apart — so the successor is admitted as a window of its
    // own before the handover can be recognised, and the handover then retires
    // the surface the application stopped showing.
    let added = harness
        .mock_state
        .spawn_window(TEST_PROCESS_ID, TEST_WORKSPACE_ID, 1, frame);
    harness.mock_state.os_withdraw_window(0);
    harness
        .world()
        .trigger(SpawnWindowTrigger::new(vec![added]));
    harness.pump_frames(30);
    harness.run(vec![crate::events::Event::SpaceHandover {
        left: 0,
        joined: 1,
        space_id: TEST_WORKSPACE_ID,
    }]);
    harness.pump_frames(60);

    assert_eq!(
        find_window_entity(1, harness.world()),
        original,
        "the window keeps its entity after its tab bar is destroyed and rebuilt"
    );
    let strip = harness
        .world()
        .query::<&LayoutStrip>()
        .single(harness.world())
        .unwrap();
    assert_eq!(
        strip.len(),
        1,
        "a destroyed-then-rebuilt tab bar must not add a column"
    );
}

#[test]
fn handover_preserves_column_and_padding_without_touching_other_spaces() {
    let other_space = TEST_WORKSPACE_ID + 1;
    let mut harness = TestHarness::new()
        .with_display(
            TEST_DISPLAY_ID,
            IRect::new(0, 0, TEST_DISPLAY_WIDTH, TEST_DISPLAY_HEIGHT),
            vec![TEST_WORKSPACE_ID, other_space],
        )
        .with_windows(1)
        .with_workspace_window(9, other_space, |_| {});
    harness.pump_frames(30);
    let original = find_window_entity(0, harness.world());
    let sibling = find_window_entity(9, harness.world());
    let before = {
        let mut query = harness.world().query::<&LayoutStrip>();
        let strip = query
            .iter(harness.world())
            .find(|strip| strip.id() == TEST_WORKSPACE_ID)
            .unwrap();
        strip
            .column_state(strip.index_of(original).unwrap())
            .unwrap()
            .clone()
    };
    let padding = {
        let mut window = harness.world().get_mut::<Window>(original).unwrap();
        window.set_padding(crate::manager::WindowPadding::new(13, 7));
        window.padding()
    };
    let frame = harness.mock_state.actual_window_frame(0).unwrap();
    let next = harness
        .mock_state
        .spawn_window(TEST_PROCESS_ID, TEST_WORKSPACE_ID, 1, frame);
    published(&harness, 0, false);
    harness.world().trigger(SpawnWindowTrigger::new(vec![next]));
    harness.pump_frames(10);
    handover(&mut harness, 0, 1);
    harness.pump_frames(20);
    assert_eq!(find_window_entity(1, harness.world()), original);
    let window = harness.world().get::<Window>(original).unwrap();
    assert_eq!(window.padding(), padding);
    let mut query = harness.world().query::<&LayoutStrip>();
    for strip in query.iter(harness.world()) {
        if strip.id() == TEST_WORKSPACE_ID {
            let current = strip
                .column_state(strip.index_of(original).unwrap())
                .unwrap();
            assert_eq!(current.id, before.id);
            assert_eq!(current.width, before.width);
            assert_eq!(strip.len(), 1);
        } else {
            assert!(
                !strip.contains(original),
                "handover must not insert into another Space"
            );
            assert!(strip.contains(sibling));
            assert_eq!(strip.len(), 1);
        }
    }
}

#[test]
fn event_before_successor_admission_rebinds_when_it_arrives() {
    let mut harness = TestHarness::new().with_windows(1);
    harness.pump_frames(30);
    let original = find_window_entity(0, harness.world());
    handover(&mut harness, 0, 1);
    harness.pump_frames(5);
    let frame = harness.mock_state.actual_window_frame(0).unwrap();
    let next = harness
        .mock_state
        .spawn_window(TEST_PROCESS_ID, TEST_WORKSPACE_ID, 1, frame);
    published(&harness, 0, false);
    harness.world().trigger(SpawnWindowTrigger::new(vec![next]));
    harness.pump_frames(40);
    assert_eq!(find_window_entity(1, harness.world()), original);
}

#[test]
fn handover_deadline_is_not_renewed_while_inventory_is_unreadable() {
    let mut harness = TestHarness::new().with_windows(2);
    harness.pump_frames(30);
    let original = find_window_entity(0, harness.world());
    let successor = find_window_entity(1, harness.world());
    harness
        .mock_state
        .set_application_inventory_complete(TEST_PROCESS_ID, false);
    handover(&mut harness, 0, 1);
    harness.pump_frames(200);
    harness
        .mock_state
        .set_application_inventory_complete(TEST_PROCESS_ID, true);
    harness.pump_frames(30);
    assert_eq!(find_window_entity(0, harness.world()), original);
    assert_eq!(find_window_entity(1, harness.world()), successor);
}

#[test]
fn handover_rejects_a_different_space() {
    let mut harness = TestHarness::new().with_windows(2);
    harness.pump_frames(30);
    let original = find_window_entity(0, harness.world());
    let successor = find_window_entity(1, harness.world());
    harness
        .world()
        .write_message(crate::events::Event::SpaceHandover {
            left: 0,
            joined: 1,
            space_id: TEST_WORKSPACE_ID + 99,
        });
    harness.pump_frames(30);
    assert_eq!(find_window_entity(0, harness.world()), original);
    assert_eq!(find_window_entity(1, harness.world()), successor);
}

#[test]
fn ax_candidate_waits_for_handover_without_publishing_an_extra_window() {
    let mut harness = TestHarness::new().with_windows(1);
    harness.pump_frames(30);
    harness
        .world()
        .insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
            std::time::Duration::from_millis(16),
        ));
    let original = find_window_entity(0, harness.world());
    let frame = harness.mock_state.actual_window_frame(0).unwrap();
    let candidate = harness
        .mock_state
        .spawn_window(TEST_PROCESS_ID, TEST_WORKSPACE_ID, 1, frame);
    published(&harness, 0, false);
    let mut cursor = bevy::ecs::message::MessageCursor::<crate::events::Event>::default();
    harness
        .world()
        .trigger(SpawnWindowTrigger::new(vec![candidate]));
    harness.pump_frames(2);
    assert!(!tracked_window_ids(&mut harness).contains(&1));
    assert_eq!(harness.mock_state.position_write_attempts(1), 0);
    handover(&mut harness, 0, 1);
    for _ in 0..20 {
        harness.pump_frames(1);
        for event in cursor.read(harness.world().resource::<Messages<crate::events::Event>>()) {
            assert!(
                !matches!(
                    event,
                    crate::events::Event::WindowSpawned { window_id: 1, .. }
                ),
                "a handover candidate must not publish an independent window birth"
            );
        }
    }
    assert_eq!(find_window_entity(1, harness.world()), original);
}

#[test]
fn a_pending_handover_never_adopts_a_reused_source_id() {
    let mut harness = TestHarness::new().with_windows(1);
    harness.pump_frames(30);
    let original = find_window_entity(0, harness.world());
    let frame = harness.mock_state.actual_window_frame(0).unwrap();
    handover(&mut harness, 0, 1);
    harness.pump_frames(1);
    harness.world().despawn(original);
    let replacement = harness
        .mock_state
        .spawn_window(TEST_PROCESS_ID, TEST_WORKSPACE_ID, 0, frame);
    let successor = harness
        .mock_state
        .spawn_window(TEST_PROCESS_ID, TEST_WORKSPACE_ID, 1, frame);
    harness
        .world()
        .trigger(SpawnWindowTrigger::new(vec![replacement, successor]));
    harness.pump_frames(30);
    assert_ne!(
        find_window_entity(0, harness.world()),
        find_window_entity(1, harness.world())
    );
}

#[test]
fn a_known_handover_holds_ax_destruction_until_its_successor_arrives() {
    let mut harness = TestHarness::new().with_windows(1);
    harness.pump_frames(30);
    let original = find_window_entity(0, harness.world());
    let frame = harness.mock_state.actual_window_frame(0).unwrap();
    handover(&mut harness, 0, 1);
    harness.pump_frames(1);
    harness.mock_state.os_close_window(0);
    harness.pump_frames(2);
    assert!(harness.world().get::<Window>(original).is_some());
    let candidate = harness
        .mock_state
        .spawn_window(TEST_PROCESS_ID, TEST_WORKSPACE_ID, 1, frame);
    harness
        .world()
        .trigger(SpawnWindowTrigger::new(vec![candidate]));
    harness.pump_frames(12);
    assert_eq!(find_window_entity(1, harness.world()), original);
}

#[test]
fn finder_close_before_space_handover_keeps_the_original_column() {
    let mut harness = TestHarness::new().with_windows(1);
    harness.pump_frames(30);
    harness
        .world()
        .insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
            std::time::Duration::from_millis(16),
        ));
    let original = find_window_entity(0, harness.world());
    let frame = harness.mock_state.actual_window_frame(0).unwrap();
    harness.mock_state.os_close_window(0);
    // Real Finder trace: disappearance retires the source 28 ms before the pair.
    harness.pump_frames(2);
    let successor = harness
        .mock_state
        .spawn_window(TEST_PROCESS_ID, TEST_WORKSPACE_ID, 1, frame);
    harness
        .world()
        .trigger(SpawnWindowTrigger::new(vec![successor]));
    handover(&mut harness, 0, 1);
    harness.pump_frames(20);
    assert_eq!(find_window_entity(1, harness.world()), original);
}

#[test]
fn finder_audit_retirement_before_space_handover_keeps_the_original_column() {
    let mut harness = TestHarness::new().with_windows(1);
    harness.pump_frames(30);
    harness
        .world()
        .insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
            std::time::Duration::from_millis(16),
        ));
    let original = find_window_entity(0, harness.world());
    let frame = harness.mock_state.actual_window_frame(0).unwrap();
    harness.mock_state.os_vanish_window(0);
    harness
        .world()
        .write_message(crate::events::Event::WindowDestroyed {
            window_id: 0,
            source: crate::events::DestroySource::SpaceNotification,
            incarnation: None,
        });
    // Real Finder trace: disappearance retires the source 28 ms before the pair.
    harness.pump_frames(2);
    let successor = harness
        .mock_state
        .spawn_window(TEST_PROCESS_ID, TEST_WORKSPACE_ID, 1, frame);
    harness
        .world()
        .trigger(SpawnWindowTrigger::new(vec![successor]));
    handover(&mut harness, 0, 1);
    harness.pump_frames(20);
    assert_eq!(find_window_entity(1, harness.world()), original);
}

#[test]
fn retirement_without_a_handover_expires_instead_of_renewing() {
    let mut harness = TestHarness::new().with_windows(1);
    harness.pump_frames(30);
    harness
        .world()
        .insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
            std::time::Duration::from_millis(16),
        ));
    let original = find_window_entity(0, harness.world());
    harness.mock_state.os_close_window(0);
    harness.pump_frames(2);
    assert!(harness.world().get::<Window>(original).is_some());
    harness.pump_frames(10);
    assert!(harness.world().get::<Window>(original).is_none());
}

#[test]
fn delayed_retirement_does_not_destroy_a_reused_native_id() {
    let mut harness = TestHarness::new().with_windows(1);
    harness.pump_frames(30);
    harness
        .world()
        .insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
            std::time::Duration::from_millis(16),
        ));
    let frame = harness.mock_state.actual_window_frame(0).unwrap();
    harness.mock_state.os_close_window(0);
    harness.pump_frames(2);
    let replacement = harness
        .mock_state
        .spawn_window(TEST_PROCESS_ID, TEST_WORKSPACE_ID, 0, frame);
    let incarnation = replacement.incarnation();
    harness
        .world()
        .trigger(SpawnWindowTrigger::new(vec![replacement]));
    harness.pump_frames(20);
    let entity = find_window_entity(0, harness.world());
    assert_eq!(
        harness.world().get::<Window>(entity).unwrap().incarnation(),
        incarnation
    );
}

#[test]
fn a_destroyed_ax_root_retires_even_while_window_server_retains_its_surface() {
    let mut harness = TestHarness::new().with_windows(1);
    harness.pump_frames(30);
    let original = find_window_entity(0, harness.world());
    harness.mock_state.update_window(0, |window| {
        window.role_error = Some(accessibility_sys::kAXErrorInvalidUIElement);
    });
    harness.mock_state.os_withdraw_window(0);
    harness.pump_frames(40);
    assert!(harness.world().get::<Window>(original).is_none());
}

#[test]
fn an_unreadable_ax_root_is_not_retired_while_its_surface_exists() {
    let mut harness = TestHarness::new().with_windows(1);
    harness.pump_frames(30);
    let original = find_window_entity(0, harness.world());
    harness.mock_state.update_window(0, |window| {
        window.role_error = Some(accessibility_sys::kAXErrorCannotComplete);
    });
    harness.mock_state.os_withdraw_window(0);
    harness.pump_frames(40);
    assert!(harness.world().get::<Window>(original).is_some());
}

#[test]
fn invalid_ax_root_with_retained_surface_still_accepts_the_space_handover() {
    let mut harness = TestHarness::new().with_windows(1);
    harness.pump_frames(30);
    harness
        .world()
        .insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
            std::time::Duration::from_millis(16),
        ));
    let original = find_window_entity(0, harness.world());
    let frame = harness.mock_state.actual_window_frame(0).unwrap();
    harness.mock_state.update_window(0, |window| {
        window.role_error = Some(accessibility_sys::kAXErrorInvalidUIElement);
    });
    harness.mock_state.os_withdraw_window(0);
    harness
        .world()
        .write_message(crate::events::Event::ReconcileWindows {
            scope: crate::events::ReconcileScope::Application(TEST_PROCESS_ID),
        });
    harness.pump_frames(2);
    let successor = harness
        .mock_state
        .spawn_window(TEST_PROCESS_ID, TEST_WORKSPACE_ID, 1, frame);
    harness
        .world()
        .trigger(SpawnWindowTrigger::new(vec![successor]));
    handover(&mut harness, 0, 1);
    harness.pump_frames(20);
    assert_eq!(find_window_entity(1, harness.world()), original);
}
