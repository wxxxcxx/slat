//! Raw Space handover evidence and the substitution it may name.
//!
//! The `WindowServer` reports a native tab change as a join and a leave that
//! arrive microseconds apart, but the same instant also carries the joins and
//! leaves of auxiliary surfaces (an input-method popup, an autocomplete panel)
//! and of whole-Space changes. Pairing lives in ECS intake, where the tracked
//! window set is known, so an auxiliary surface cannot consume the pair a real
//! successor still needs. These tests replay the captured failure, its
//! reorderings, and the ambiguity cases that must never merge.

use std::time::Instant;

use bevy::prelude::*;

use super::*;
use crate::ecs::SpawnWindowTrigger;
use crate::ecs::layout::LayoutStrip;
use crate::platform::WinID;

/// A 16 ms ECS frame, so a pairing window measured on the ECS clock spans
/// several frames instead of being crossed by a single slow one.
fn fast_frames(harness: &mut TestHarness) {
    harness
        .world()
        .insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
            std::time::Duration::from_millis(16),
        ));
}

/// Publishes a window as gone from the Space's presentation list, the way a
/// native tab change does before the successor is shown.
fn withdrawn(harness: &TestHarness, id: WinID) {
    harness.mock_state.update_window(id, |window| {
        window.published = false;
        window.ordered_out = true;
        window.visible = false;
    });
}

/// The entity carrying this native id, if Spool still tracks one.
fn window_entity(world: &mut World, id: WinID) -> Option<Entity> {
    let mut query = world.query::<(Entity, &Window)>();
    query
        .iter(world)
        .find(|(_, window)| window.id() == id)
        .map(|(entity, _)| entity)
}

fn strip_len(harness: &mut TestHarness) -> usize {
    harness
        .world()
        .query::<&LayoutStrip>()
        .single(harness.world())
        .map_or(0, LayoutStrip::len)
}

/// How many native windows Spool tracks at all.
fn tracked(harness: &mut TestHarness) -> usize {
    harness
        .world()
        .query::<&Window>()
        .iter(harness.world())
        .count()
}

fn layout_entity(harness: &mut TestHarness) -> Option<Entity> {
    let strip = harness
        .world()
        .query::<&LayoutStrip>()
        .single(harness.world())
        .ok()?;
    let column = strip.get(0).ok()?;
    let item = column.items().first()?;
    (item.members().len() == 1).then(|| item.members()[0])
}

/// One raw half, as the notification callback emits it.
fn half(harness: &mut TestHarness, space: WorkspaceId, id: WinID, joined: bool, at: Instant) {
    harness
        .world()
        .write_message(crate::events::Event::SpaceHandoverHalf {
            space_id: space,
            window_id: id,
            joined,
            at,
        });
}

/// The captured triple: a successor joins, an untracked input-method popup's
/// surface is destroyed, and only then does the tracked old tab leave.
fn triple(harness: &mut TestHarness, popup: WinID, joined: WinID, left: WinID) {
    let at = Instant::now();
    half(harness, TEST_WORKSPACE_ID, joined, true, at);
    half(harness, TEST_WORKSPACE_ID, popup, false, at);
    half(harness, TEST_WORKSPACE_ID, left, false, at);
}

/// The regression: the popup's leave arrived between the successor's join and
/// the tracked tab's leave. A callback that paired greedily spent the join on
/// the popup, emitted an edge naming a window Spool never tracked, and left the
/// real pair incomplete — so the successor was admitted as a second layout
/// window while the original kept rendering at a surface that no longer existed.
#[test]
fn an_auxiliary_surface_cannot_consume_the_successor_pair() {
    let mut harness = TestHarness::new().with_windows(1).with_focused_window(0);
    harness.pump_frames(30);
    let original = find_window_entity(0, harness.world());
    let frame = harness.mock_state.actual_window_frame(0).unwrap();
    let successor = harness
        .mock_state
        .spawn_window(TEST_PROCESS_ID, TEST_WORKSPACE_ID, 1, frame);
    withdrawn(&harness, 0);
    harness.mock_state.focus_window(1);

    triple(&mut harness, 3, 1, 0);
    harness.pump_frames(5);
    harness
        .world()
        .trigger(SpawnWindowTrigger::new(vec![successor]));
    harness.pump_frames(80);

    assert_eq!(
        window_entity(harness.world(), 1),
        Some(original),
        "the tracked tab's own leave pairs with the successor, not the popup's"
    );
    assert_eq!(
        window_entity(harness.world(), 0),
        None,
        "the replaced surface is gone from the surviving entity"
    );
    assert_eq!(
        strip_len(&mut harness),
        1,
        "no second layout window appears"
    );
    assert_eq!(layout_entity(&mut harness), Some(original));
}

/// Delivery order is not pinned. The tracked leave arriving first must pair
/// just as well, because each half waits for its partner.
#[test]
fn the_pair_survives_the_opposite_delivery_order() {
    let mut harness = TestHarness::new().with_windows(1).with_focused_window(0);
    harness.pump_frames(30);
    let original = find_window_entity(0, harness.world());
    let frame = harness.mock_state.actual_window_frame(0).unwrap();
    let successor = harness
        .mock_state
        .spawn_window(TEST_PROCESS_ID, TEST_WORKSPACE_ID, 1, frame);
    withdrawn(&harness, 0);
    harness.mock_state.focus_window(1);

    let at = Instant::now();
    half(&mut harness, TEST_WORKSPACE_ID, 0, false, at);
    half(&mut harness, TEST_WORKSPACE_ID, 3, false, at);
    half(&mut harness, TEST_WORKSPACE_ID, 1, true, at);
    harness.pump_frames(5);
    harness
        .world()
        .trigger(SpawnWindowTrigger::new(vec![successor]));
    harness.pump_frames(80);

    assert_eq!(window_entity(harness.world(), 1), Some(original));
    assert_eq!(strip_len(&mut harness), 1);
}

/// A successor whose AX root and intake staging arrive a frame or more after
/// the pair is not discarded: the edge keeps its existing deadline, and the
/// later staging is what qualifies it.
#[test]
fn a_pair_waiting_for_its_successor_commits_when_it_arrives() {
    let mut harness = TestHarness::new().with_windows(1).with_focused_window(0);
    harness.pump_frames(30);
    let original = find_window_entity(0, harness.world());
    let frame = harness.mock_state.actual_window_frame(0).unwrap();

    triple(&mut harness, 3, 1, 0);
    harness.pump_frames(3);
    assert_eq!(
        window_entity(harness.world(), 1),
        None,
        "the successor is not admitted while the pair is unresolved"
    );
    assert_eq!(
        window_entity(harness.world(), 0),
        Some(original),
        "and the departure is not guessed at either"
    );

    withdrawn(&harness, 0);
    let successor = harness
        .mock_state
        .spawn_window(TEST_PROCESS_ID, TEST_WORKSPACE_ID, 1, frame);
    harness
        .world()
        .trigger(SpawnWindowTrigger::new(vec![successor]));
    harness.pump_frames(80);

    assert_eq!(window_entity(harness.world(), 1), Some(original));
    assert_eq!(strip_len(&mut harness), 1);
}

/// The 50 ms window bounds the distance between the notifications' own
/// timestamps, never the time ECS took to read them: a pair queued together
/// still pairs when a frame runs late.
#[test]
fn halves_read_a_frame_late_are_still_judged_by_their_arrival_times() {
    let mut harness = TestHarness::new().with_windows(1).with_focused_window(0);
    harness.pump_frames(30);
    let original = find_window_entity(0, harness.world());
    let frame = harness.mock_state.actual_window_frame(0).unwrap();
    let successor = harness
        .mock_state
        .spawn_window(TEST_PROCESS_ID, TEST_WORKSPACE_ID, 1, frame);
    withdrawn(&harness, 0);
    harness
        .world()
        .trigger(SpawnWindowTrigger::new(vec![successor]));
    harness.pump_frames(2);

    let at = Instant::now()
        .checked_sub(std::time::Duration::from_millis(300))
        .unwrap();
    half(&mut harness, TEST_WORKSPACE_ID, 1, true, at);
    half(&mut harness, TEST_WORKSPACE_ID, 0, false, at);
    harness.pump_frames(60);

    assert_eq!(
        window_entity(harness.world(), 1),
        Some(original),
        "the pair is one handover because it arrived as one, not because it was read promptly"
    );
    assert_eq!(strip_len(&mut harness), 1);
}

/// A repeated notification is the same half, not a second one. It must not
/// create another edge or extend the one already waiting.
#[test]
fn a_repeated_half_does_not_add_a_second_edge() {
    let mut harness = TestHarness::new().with_windows(1).with_focused_window(0);
    harness.pump_frames(30);
    let original = find_window_entity(0, harness.world());
    let frame = harness.mock_state.actual_window_frame(0).unwrap();
    let successor = harness
        .mock_state
        .spawn_window(TEST_PROCESS_ID, TEST_WORKSPACE_ID, 1, frame);
    withdrawn(&harness, 0);
    harness.mock_state.focus_window(1);

    let at = Instant::now();
    half(&mut harness, TEST_WORKSPACE_ID, 1, true, at);
    half(&mut harness, TEST_WORKSPACE_ID, 1, true, at);
    half(&mut harness, TEST_WORKSPACE_ID, 0, false, at);
    half(&mut harness, TEST_WORKSPACE_ID, 0, false, at);
    harness.pump_frames(5);
    harness
        .world()
        .trigger(SpawnWindowTrigger::new(vec![successor]));
    harness.pump_frames(80);

    assert_eq!(window_entity(harness.world(), 1), Some(original));
    assert_eq!(strip_len(&mut harness), 1, "one pair, one substitution");
}

/// Two tracked windows leave the same Space at once. Nothing says which one the
/// successor continues, so neither may be rebound.
#[test]
fn two_tracked_departures_with_one_successor_never_merge() {
    let mut harness = TestHarness::new().with_windows(2).with_focused_window(0);
    harness.pump_frames(30);
    let first = find_window_entity(0, harness.world());
    let second = find_window_entity(1, harness.world());
    let frame = harness.mock_state.actual_window_frame(0).unwrap();
    let successor = harness
        .mock_state
        .spawn_window(TEST_PROCESS_ID, TEST_WORKSPACE_ID, 2, frame);
    withdrawn(&harness, 0);
    withdrawn(&harness, 1);

    let at = Instant::now();
    half(&mut harness, TEST_WORKSPACE_ID, 2, true, at);
    half(&mut harness, TEST_WORKSPACE_ID, 0, false, at);
    half(&mut harness, TEST_WORKSPACE_ID, 1, false, at);
    harness.pump_frames(5);
    harness
        .world()
        .trigger(SpawnWindowTrigger::new(vec![successor]));
    harness.pump_frames(80);

    assert_eq!(window_entity(harness.world(), 0), Some(first));
    assert_eq!(window_entity(harness.world(), 1), Some(second));
    let successor = window_entity(harness.world(), 2).expect("the successor is still admitted");
    assert!(
        successor != first && successor != second,
        "the successor is not merged into either departure"
    );
    assert_eq!(
        strip_len(&mut harness),
        3,
        "neither original is retired and the new surface is admitted ordinarily"
    );
}

/// One tracked window leaves while two other surfaces join. The successor is a
/// guess, so the departure is not rebound.
#[test]
fn one_departure_with_two_joining_surfaces_never_merges() {
    let mut harness = TestHarness::new().with_windows(1).with_focused_window(0);
    harness.pump_frames(30);
    let original = find_window_entity(0, harness.world());
    let frame = harness.mock_state.actual_window_frame(0).unwrap();
    let first = harness
        .mock_state
        .spawn_window(TEST_PROCESS_ID, TEST_WORKSPACE_ID, 1, frame);
    let second = harness
        .mock_state
        .spawn_window(TEST_PROCESS_ID, TEST_WORKSPACE_ID, 2, frame);
    withdrawn(&harness, 0);

    let at = Instant::now();
    half(&mut harness, TEST_WORKSPACE_ID, 1, true, at);
    half(&mut harness, TEST_WORKSPACE_ID, 2, true, at);
    half(&mut harness, TEST_WORKSPACE_ID, 0, false, at);
    harness.pump_frames(5);
    harness
        .world()
        .trigger(SpawnWindowTrigger::new(vec![first, second]));
    harness.pump_frames(80);

    assert_eq!(
        window_entity(harness.world(), 0),
        Some(original),
        "an ambiguous successor never replaces the departure"
    );
    let first = window_entity(harness.world(), 1).expect("both surfaces are still admitted");
    let second = window_entity(harness.world(), 2).expect("both surfaces are still admitted");
    assert!(
        first != original && second != original,
        "neither joining surface claims the departure's identity"
    );
    assert_eq!(
        tracked(&mut harness),
        3,
        "two ordinary windows and the survivor"
    );
}

/// A Space change moves every window it touches, so its joins and leaves are
/// not a substitution. Its own observation refuses them.
#[test]
fn a_space_change_burst_is_never_paired() {
    let mut harness = TestHarness::new().with_windows(1).with_focused_window(0);
    harness.pump_frames(30);
    let original = find_window_entity(0, harness.world());
    let frame = harness.mock_state.actual_window_frame(0).unwrap();
    let successor = harness
        .mock_state
        .spawn_window(TEST_PROCESS_ID, TEST_WORKSPACE_ID, 1, frame);
    withdrawn(&harness, 0);

    let at = Instant::now();
    harness
        .world()
        .write_message(crate::events::Event::SpaceTransitionObserved { at });
    half(&mut harness, TEST_WORKSPACE_ID, 1, true, at);
    half(&mut harness, TEST_WORKSPACE_ID, 0, false, at);
    harness.pump_frames(5);
    harness
        .world()
        .trigger(SpawnWindowTrigger::new(vec![successor]));
    harness.pump_frames(80);

    assert_eq!(
        window_entity(harness.world(), 0),
        Some(original),
        "a Space change's leaves do not authorize a rebinding"
    );
    assert_ne!(window_entity(harness.world(), 1), Some(original));
}

/// With no tracked departure there is nothing to rebind, so a lone join beside
/// an auxiliary leave names no substitution at all.
#[test]
fn an_untracked_leave_without_a_tracked_partner_changes_nothing() {
    let mut harness = TestHarness::new().with_windows(1).with_focused_window(0);
    harness.pump_frames(30);
    let original = find_window_entity(0, harness.world());

    let at = Instant::now();
    half(&mut harness, TEST_WORKSPACE_ID, 3, true, at);
    half(&mut harness, TEST_WORKSPACE_ID, 4, false, at);
    harness.pump_frames(60);

    assert_eq!(window_entity(harness.world(), 0), Some(original));
    assert_eq!(window_entity(harness.world(), 3), None);
    assert_eq!(window_entity(harness.world(), 4), None);
    assert_eq!(strip_len(&mut harness), 1);
}

/// An auxiliary surface joins as well as leaves. It arrives beside the real
/// successor, and neither is staged yet, so both pairs are undecided evidence:
/// the successor must survive until it is known rather than being spent on the
/// surface that will never become a window.
///
/// The joins and the leave all carry instants inside one pairing window, which
/// is what makes them one handover at all; only the successor's admission lags.
#[test]
fn an_auxiliary_join_does_not_steal_the_pair() {
    let mut harness = TestHarness::new().with_windows(1).with_focused_window(0);
    harness.pump_frames(30);
    let original = find_window_entity(0, harness.world());
    let frame = harness.mock_state.actual_window_frame(0).unwrap();
    withdrawn(&harness, 0);

    let at = Instant::now();
    half(&mut harness, TEST_WORKSPACE_ID, 5, true, at);
    half(&mut harness, TEST_WORKSPACE_ID, 1, true, at);
    half(&mut harness, TEST_WORKSPACE_ID, 0, false, at);
    harness.pump_frames(2);
    assert_eq!(
        window_entity(harness.world(), 0),
        Some(original),
        "neither pair is decided while no successor is known"
    );

    // The real successor is published on a later frame, still inside the
    // existing edge's own deadline.
    let successor = harness
        .mock_state
        .spawn_window(TEST_PROCESS_ID, TEST_WORKSPACE_ID, 1, frame);
    harness.mock_state.focus_window(1);
    harness
        .world()
        .trigger(SpawnWindowTrigger::new(vec![successor]));
    harness.pump_frames(80);

    assert_eq!(
        window_entity(harness.world(), 1),
        Some(original),
        "the only admissible successor continues the departure"
    );
    assert_eq!(strip_len(&mut harness), 1);
}

/// A commit that is not natively ready yet is not a decision.
///
/// The successor is admissible, so its edge commits and keeps the existing
/// deadline; `validate` then finds the surface not yet ready and the edge
/// survives. Its halves must survive with it: a second admissible successor
/// joining inside the original pairing window has to be able to compete with
/// it. Consuming the evidence at classification time would erase the only rival
/// and let the first candidate commit once it became ready — the first-wins
/// outcome the ambiguity rule exists to prevent.
#[test]
fn a_wait_commit_keeps_its_evidence_for_a_later_competitor() {
    let mut harness = TestHarness::new().with_windows(1).with_focused_window(0);
    harness.pump_frames(30);
    fast_frames(&mut harness);
    let original = find_window_entity(0, harness.world());
    let frame = harness.mock_state.actual_window_frame(0).unwrap();
    let first = harness
        .mock_state
        .spawn_window(TEST_PROCESS_ID, TEST_WORKSPACE_ID, 1, frame);
    withdrawn(&harness, 0);
    // The full-screen query fails, so validation of this candidate waits
    // rather than deciding.
    harness.mock_state.fail_full_screen_queries(1, 50);

    let at = Instant::now();
    half(&mut harness, TEST_WORKSPACE_ID, 0, false, at);
    half(&mut harness, TEST_WORKSPACE_ID, 1, true, at);
    harness
        .world()
        .trigger(SpawnWindowTrigger::new(vec![first]));
    harness.pump_frames(2);
    assert_eq!(
        window_entity(harness.world(), 0),
        Some(original),
        "a not-yet-ready commit does not rebind"
    );

    // A second admissible successor inside the ORIGINAL pairing window.
    let second = harness
        .mock_state
        .spawn_window(TEST_PROCESS_ID, TEST_WORKSPACE_ID, 2, frame);
    half(
        &mut harness,
        TEST_WORKSPACE_ID,
        2,
        true,
        at + std::time::Duration::from_millis(20),
    );
    // The first candidate becomes ready. Under the premature-consumption bug
    // its rival's evidence would already be gone, so this frame would commit
    // the first successor; the fixed batch must refuse both instead.
    harness.mock_state.fail_full_screen_queries(1, 0);
    harness
        .world()
        .trigger(SpawnWindowTrigger::new(vec![second]));
    harness.pump_frames(40);

    assert_eq!(
        window_entity(harness.world(), 0),
        Some(original),
        "two admissible successors must refuse rather than commit the first"
    );
    let first = window_entity(harness.world(), 1)
        .expect("the first successor is still admitted as its own window");
    let second = window_entity(harness.world(), 2)
        .expect("the second successor is still admitted as its own window");
    assert!(
        first != original && second != original,
        "neither candidate claims the departure's identity"
    );
    assert_eq!(
        strip_len(&mut harness),
        3,
        "three ordinary windows, no merge"
    );
}
