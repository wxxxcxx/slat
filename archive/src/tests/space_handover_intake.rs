//! Raw `SpaceHandoverHalf` intake: pairing is judged on the notification
//! callbacks' own instants, and only a paired leave/join of one Space may
//! rebind a window (ADR 0013). No title, geometry or application name is
//! ever continuity evidence.
//!
//! These drive the private intake through the ordinary ECS schedule, so the
//! assertions are about what a caller observes: which `Entity` a native id
//! answers with, how many layout columns exist, and whether a staged surface
//! was admitted as a window of its own.

use std::time::{Duration, Instant};

use bevy::prelude::*;
use bevy::time::TimeUpdateStrategy;

use super::*;
use crate::ecs::SpawnWindowTrigger;
use crate::ecs::layout::LayoutStrip;
use crate::events::Event;
use crate::platform::{WinID, WorkspaceId};

/// A fixed 16 ms ECS frame. Callback instants are supplied by the test, so no
/// assertion depends on real elapsed wall time.
fn fixed_frames(harness: &mut TestHarness) {
    harness
        .world()
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
            16,
        )));
}

/// A callback instant `ms` in the past, so a test can present a notification
/// that was queued long before the frame that reads it.
fn ago(ms: u64) -> Instant {
    Instant::now()
        .checked_sub(Duration::from_millis(ms))
        .expect("a test duration fits in the monotonic clock")
}

/// One raw half exactly as the `WindowServer` callback reports it.
fn half(harness: &mut TestHarness, space: WorkspaceId, window: WinID, joined: bool, at: Instant) {
    harness.world().write_message(Event::SpaceHandoverHalf {
        space_id: space,
        window_id: window,
        joined,
        at,
    });
}

/// Publishes a window as gone from the Space's presentation list, the way the
/// outgoing tab is once the successor has replaced it. Without this the mock
/// keeps offering the departed native id and reconciliation re-admits it as an
/// ordinary window, which is not what the substitution leaves behind.
fn withdrawn(harness: &TestHarness, id: WinID) {
    harness.mock_state.update_window(id, |window| {
        window.published = false;
        window.ordered_out = true;
        window.visible = false;
    });
}

fn tracked_ids(harness: &mut TestHarness) -> Vec<WinID> {
    let mut ids = harness
        .world()
        .query::<&Window>()
        .iter(harness.world())
        .map(|window| window.id())
        .collect::<Vec<_>>();
    ids.sort_unstable();
    ids
}

/// Stage a successor the way a native surface appears: the application reports
/// a window Spool does not track yet, so intake holds it until an event says
/// what it replaces.
fn stage_successor(harness: &mut TestHarness, id: WinID) {
    let frame = harness
        .mock_state
        .actual_window_frame(0)
        .expect("the original window has a frame");
    let successor = harness
        .mock_state
        .spawn_window(TEST_PROCESS_ID, TEST_WORKSPACE_ID, id, frame);
    harness
        .world()
        .trigger(SpawnWindowTrigger::new(vec![successor]));
}

/// The operator's real burst: a tab change emits the successor's join, an
/// auxiliary surface's leave that Spool has never tracked, and the outgoing
/// tab's leave within microseconds of one another.
///
/// The untracked leave names nothing Spool owns and must not consume the
/// successor's join; the tracked departure is the only side a substitution can
/// be read from, so the original `Entity` keeps the slot.
#[test]
fn a_pair_ignores_an_untracked_leave_between_join_and_source_leave() {
    let mut harness = TestHarness::new().with_windows(1).with_focused_window(0);
    harness.pump_frames(30);
    fixed_frames(&mut harness);
    let original = find_window_entity(0, harness.world());
    stage_successor(&mut harness, 1);
    harness.pump_frames(1);

    let at = Instant::now();
    half(&mut harness, TEST_WORKSPACE_ID, 1, true, at);
    half(&mut harness, TEST_WORKSPACE_ID, 999, false, at);
    half(&mut harness, TEST_WORKSPACE_ID, 0, false, at);
    harness.pump_frames(10);

    assert_eq!(
        find_window_entity(1, harness.world()),
        original,
        "the tracked departure paired with the successor's join must rebind the original entity"
    );
    assert_eq!(
        tracked_ids(&mut harness),
        vec![1],
        "one substitution is one layout window; the auxiliary popup is not a window"
    );
    let strip = harness
        .world()
        .query::<&LayoutStrip>()
        .single(harness.world())
        .unwrap();
    assert_eq!(strip.len(), 1, "a tab substitution must not add a column");
}

/// The callbacks can be read a frame late. A leave queued 100 ms before the
/// frame that reads it must still pair with a partner 1 ms after it on the
/// next frame: the pair is judged on the notifications' own instants, while
/// retention only has to survive the frame boundary.
#[test]
fn delayed_callback_halves_still_pair_across_a_frame_boundary() {
    let mut harness = TestHarness::new().with_windows(1).with_focused_window(0);
    harness.pump_frames(30);
    fixed_frames(&mut harness);
    let original = find_window_entity(0, harness.world());
    stage_successor(&mut harness, 1);
    harness.pump_frames(1);

    let left_at = ago(100);
    half(&mut harness, TEST_WORKSPACE_ID, 0, false, left_at);
    harness.pump_frames(1);
    half(
        &mut harness,
        TEST_WORKSPACE_ID,
        1,
        true,
        left_at + Duration::from_millis(1),
    );
    harness.pump_frames(10);

    assert_eq!(
        find_window_entity(1, harness.world()),
        original,
        "a pair 1 ms apart is one handover even when intake reads it a frame late"
    );
    assert_eq!(tracked_ids(&mut harness), vec![1]);
    let strip = harness
        .world()
        .query::<&LayoutStrip>()
        .single(harness.world())
        .unwrap();
    assert_eq!(strip.len(), 1);
}

/// A repeated half is the same notification arriving again. Keeping its first
/// instant is what stops a duplicate from renewing the pairing window: without
/// that, a resent leave 40 ms after the original would sit 20 ms from a join
/// that is 60 ms past the real departure, and silently rebind a live window.
#[test]
fn a_duplicate_leave_does_not_renew_the_pairing_window() {
    let mut harness = TestHarness::new().with_windows(2).with_focused_window(0);
    harness.pump_frames(30);
    fixed_frames(&mut harness);
    let original = find_window_entity(0, harness.world());
    let successor = find_window_entity(1, harness.world());

    let base = ago(200);
    half(&mut harness, TEST_WORKSPACE_ID, 0, false, base);
    harness.pump_frames(1);
    half(
        &mut harness,
        TEST_WORKSPACE_ID,
        0,
        false,
        base + Duration::from_millis(40),
    );
    half(
        &mut harness,
        TEST_WORKSPACE_ID,
        1,
        true,
        base + Duration::from_millis(60),
    );
    harness.pump_frames(10);

    assert_eq!(
        find_window_entity(0, harness.world()),
        original,
        "the departure keeps its own window"
    );
    assert_eq!(
        find_window_entity(1, harness.world()),
        successor,
        "a resent leave must not renew the window its successor could pair with"
    );
    assert_eq!(
        tracked_ids(&mut harness),
        vec![0, 1],
        "both native ids stay their own windows; nothing is adopted"
    );
    let strip = harness
        .world()
        .query::<&LayoutStrip>()
        .single(harness.world())
        .unwrap();
    assert_eq!(
        strip.len(),
        2,
        "no substitution may collapse the two columns"
    );
}

/// Columns in the Space under test. Selecting by id keeps the helper usable
/// when a test adds a second display or another Space's strip.
fn strip_len(harness: &mut TestHarness) -> usize {
    let mut strips = harness.world().query::<&LayoutStrip>();
    strips
        .iter(harness.world())
        .find(|strip| strip.id() == TEST_WORKSPACE_ID)
        .map_or(0, LayoutStrip::len)
}

/// Arrival order is not pinned: a leave delivered before its partner waits for
/// the join just as the join waits for the leave.
#[test]
fn a_tracked_leave_delivered_before_the_join_still_pairs() {
    let mut harness = TestHarness::new().with_windows(1).with_focused_window(0);
    harness.pump_frames(30);
    fixed_frames(&mut harness);
    let original = find_window_entity(0, harness.world());
    stage_successor(&mut harness, 1);
    harness.pump_frames(1);

    let at = Instant::now();
    half(&mut harness, TEST_WORKSPACE_ID, 0, false, at);
    half(&mut harness, TEST_WORKSPACE_ID, 999, false, at);
    half(&mut harness, TEST_WORKSPACE_ID, 1, true, at);
    harness.pump_frames(10);

    assert_eq!(find_window_entity(1, harness.world()), original);
    assert_eq!(tracked_ids(&mut harness), vec![1]);
    assert_eq!(strip_len(&mut harness), 1);
}

/// Halves from two different Spaces are not one handover: a native tab change
/// happens inside a single Space, so a cross-Space pair would name a
/// substitution that never happened.
#[test]
fn halves_from_different_spaces_never_pair() {
    let mut harness = TestHarness::new().with_windows(1).with_focused_window(0);
    harness.pump_frames(30);
    fixed_frames(&mut harness);
    let original = find_window_entity(0, harness.world());
    stage_successor(&mut harness, 1);
    harness.pump_frames(1);

    let at = Instant::now();
    half(&mut harness, TEST_WORKSPACE_ID, 0, false, at);
    half(&mut harness, TEST_WORKSPACE_ID + 1, 1, true, at);
    harness.pump_frames(20);

    assert_eq!(
        find_window_entity(0, harness.world()),
        original,
        "a leave and a join on different Spaces must not rebind anything"
    );
    assert_ne!(
        find_window_entity(1, harness.world()),
        original,
        "the surface is admitted as its own window instead"
    );
    assert_eq!(tracked_ids(&mut harness), vec![0, 1]);
    assert_eq!(strip_len(&mut harness), 2);
}

/// Halves further apart than the pairing window are not one handover, however
/// they were queued: 60 ms is outside the measured 39–46µs burst.
#[test]
fn halves_more_than_the_pairing_window_apart_never_pair() {
    let mut harness = TestHarness::new().with_windows(2).with_focused_window(0);
    harness.pump_frames(30);
    fixed_frames(&mut harness);
    let original = find_window_entity(0, harness.world());
    let successor = find_window_entity(1, harness.world());

    let base = ago(100);
    half(&mut harness, TEST_WORKSPACE_ID, 0, false, base);
    half(
        &mut harness,
        TEST_WORKSPACE_ID,
        1,
        true,
        base + Duration::from_millis(60),
    );
    harness.pump_frames(20);

    assert_eq!(find_window_entity(0, harness.world()), original);
    assert_eq!(find_window_entity(1, harness.world()), successor);
    assert_eq!(tracked_ids(&mut harness), vec![0, 1]);
    assert_eq!(strip_len(&mut harness), 2);
}

/// A Space change emits a join and a leave for every window it moves, so a
/// pair read out of that burst would silently retire a live window. Halves
/// inside the settling window are refused pairing.
#[test]
fn a_space_transition_suppresses_the_halves_inside_its_settling_window() {
    let mut harness = TestHarness::new().with_windows(1).with_focused_window(0);
    harness.pump_frames(30);
    fixed_frames(&mut harness);
    let original = find_window_entity(0, harness.world());
    stage_successor(&mut harness, 1);
    harness.pump_frames(1);

    let reset = Instant::now();
    harness
        .world()
        .write_message(Event::SpaceTransitionObserved { at: reset });
    harness.pump_frames(1);
    half(
        &mut harness,
        TEST_WORKSPACE_ID,
        0,
        false,
        reset + Duration::from_millis(50),
    );
    half(
        &mut harness,
        TEST_WORKSPACE_ID,
        1,
        true,
        reset + Duration::from_millis(51),
    );
    harness.pump_frames(20);

    assert_eq!(
        find_window_entity(0, harness.world()),
        original,
        "the Space's own burst must not rebind a tracked window"
    );
    assert_ne!(find_window_entity(1, harness.world()), original);
    assert_eq!(tracked_ids(&mut harness), vec![0, 1]);
    assert_eq!(strip_len(&mut harness), 2);
}

/// The guard compares a half's own callback instant against the change, not
/// the wall clock the frame runs on: a transition read 300 ms late still
/// refuses the halves it caused 50 ms after it.
#[test]
fn a_space_transition_read_late_still_suppresses_the_halves_it_caused() {
    let mut harness = TestHarness::new().with_windows(1).with_focused_window(0);
    harness.pump_frames(30);
    fixed_frames(&mut harness);
    let original = find_window_entity(0, harness.world());
    stage_successor(&mut harness, 1);
    harness.pump_frames(1);

    let reset = ago(300);
    harness
        .world()
        .write_message(Event::SpaceTransitionObserved { at: reset });
    harness.pump_frames(1);
    half(
        &mut harness,
        TEST_WORKSPACE_ID,
        0,
        false,
        reset + Duration::from_millis(50),
    );
    half(
        &mut harness,
        TEST_WORKSPACE_ID,
        1,
        true,
        reset + Duration::from_millis(51),
    );
    harness.pump_frames(10);

    assert_eq!(find_window_entity(0, harness.world()), original);
    assert_ne!(find_window_entity(1, harness.world()), original);
    assert_eq!(tracked_ids(&mut harness), vec![0, 1]);
    assert_eq!(strip_len(&mut harness), 2);
}

/// The settling guard is bounded by the change's own instant, not by how long
/// intake remembers it: a handover well after the burst pairs normally.
#[test]
fn a_space_transition_does_not_suppress_a_later_handover() {
    let mut harness = TestHarness::new().with_windows(1).with_focused_window(0);
    harness.pump_frames(30);
    fixed_frames(&mut harness);
    let original = find_window_entity(0, harness.world());
    stage_successor(&mut harness, 1);
    harness.pump_frames(1);

    let reset = ago(300);
    harness
        .world()
        .write_message(Event::SpaceTransitionObserved { at: reset });
    harness.pump_frames(1);
    let at = reset + Duration::from_millis(250);
    half(&mut harness, TEST_WORKSPACE_ID, 0, false, at);
    half(
        &mut harness,
        TEST_WORKSPACE_ID,
        1,
        true,
        at + Duration::from_millis(1),
    );
    harness.pump_frames(10);

    assert_eq!(
        find_window_entity(1, harness.world()),
        original,
        "a handover 250 ms after the change is outside its settling window"
    );
    assert_eq!(tracked_ids(&mut harness), vec![1]);
    assert_eq!(strip_len(&mut harness), 1);
}

/// An auxiliary surface Spool has never seen cannot be a successor. Its join
/// is not admissible, so it neither steals the edge nor blocks the real
/// successor staged on the next frame.
#[test]
fn an_unknown_auxiliary_join_does_not_steal_the_successor_edge() {
    let mut harness = TestHarness::new().with_windows(1).with_focused_window(0);
    harness.pump_frames(30);
    fixed_frames(&mut harness);
    let original = find_window_entity(0, harness.world());

    // The outgoing tab's surface left the Space; the mock must stop offering it.
    withdrawn(&harness, 0);
    let at = Instant::now();
    half(&mut harness, TEST_WORKSPACE_ID, 999, true, at);
    half(&mut harness, TEST_WORKSPACE_ID, 1, true, at);
    half(&mut harness, TEST_WORKSPACE_ID, 0, false, at);
    harness.pump_frames(1);
    stage_successor(&mut harness, 1);
    harness.pump_frames(15);

    assert_eq!(
        find_window_entity(1, harness.world()),
        original,
        "the real successor still rebinds the original entity"
    );
    assert_eq!(
        tracked_ids(&mut harness),
        vec![1],
        "the unknown auxiliary join is never admitted as a window"
    );
    assert_eq!(strip_len(&mut harness), 1);
}

/// Two departures that could each name the same successor are competing
/// claims. Choosing between them would invent the identity this path exists
/// to avoid, so neither merges and the successor is an ordinary window.
#[test]
fn two_tracked_departures_with_one_successor_never_merge() {
    let mut harness = TestHarness::new().with_windows(2).with_focused_window(0);
    harness.pump_frames(30);
    fixed_frames(&mut harness);
    let first = find_window_entity(0, harness.world());
    let second = find_window_entity(1, harness.world());
    stage_successor(&mut harness, 2);
    harness.pump_frames(1);

    let at = Instant::now();
    half(&mut harness, TEST_WORKSPACE_ID, 0, false, at);
    half(&mut harness, TEST_WORKSPACE_ID, 1, false, at);
    half(&mut harness, TEST_WORKSPACE_ID, 2, true, at);
    harness.pump_frames(20);

    assert_eq!(find_window_entity(0, harness.world()), first);
    assert_eq!(find_window_entity(1, harness.world()), second);
    let joined = find_window_entity(2, harness.world());
    assert_ne!(
        joined, first,
        "one successor cannot continue two departures"
    );
    assert_ne!(joined, second);
    assert_eq!(tracked_ids(&mut harness), vec![0, 1, 2]);
    assert_eq!(strip_len(&mut harness), 3);
}

/// One departure with two admissible successors is the same ambiguity from the
/// other side: no merge, and no adoption of whichever surface looked ready.
#[test]
fn one_departure_with_two_admissible_successors_never_merges() {
    let mut harness = TestHarness::new().with_windows(2).with_focused_window(0);
    harness.pump_frames(30);
    fixed_frames(&mut harness);
    let first = find_window_entity(0, harness.world());
    let second = find_window_entity(1, harness.world());
    stage_successor(&mut harness, 2);
    harness.pump_frames(1);

    let at = Instant::now();
    half(&mut harness, TEST_WORKSPACE_ID, 0, false, at);
    half(&mut harness, TEST_WORKSPACE_ID, 1, true, at);
    half(&mut harness, TEST_WORKSPACE_ID, 2, true, at);
    harness.pump_frames(20);

    assert_eq!(find_window_entity(0, harness.world()), first);
    assert_eq!(find_window_entity(1, harness.world()), second);
    assert_ne!(find_window_entity(2, harness.world()), first);
    assert_eq!(tracked_ids(&mut harness), vec![0, 1, 2]);
    assert_eq!(strip_len(&mut harness), 3);
}

/// A staged successor whose inventory read is merely slow is still an
/// admissible candidate. Both successors compete for the one departure, so
/// the decision is the frame's own rather than whichever read completed first.
#[test]
fn two_staged_successors_with_one_ready_never_merge() {
    let mut harness = TestHarness::new().with_windows(1).with_focused_window(0);
    harness.pump_frames(30);
    fixed_frames(&mut harness);
    let original = find_window_entity(0, harness.world());
    stage_successor(&mut harness, 1);
    harness.pump_frames(1);
    harness
        .mock_state
        .omit_window_from_application_inventory(TEST_PROCESS_ID, 2, true);
    stage_successor(&mut harness, 2);
    harness.pump_frames(1);

    let at = Instant::now();
    half(&mut harness, TEST_WORKSPACE_ID, 0, false, at);
    half(&mut harness, TEST_WORKSPACE_ID, 1, true, at);
    half(&mut harness, TEST_WORKSPACE_ID, 2, true, at);
    harness.pump_frames(20);

    assert_eq!(
        find_window_entity(0, harness.world()),
        original,
        "ambiguity must not commit to whichever successor was ready first"
    );
    assert_ne!(find_window_entity(1, harness.world()), original);
    assert_ne!(find_window_entity(2, harness.world()), original);
    assert_eq!(tracked_ids(&mut harness), vec![0, 1, 2]);
    assert_eq!(strip_len(&mut harness), 3);
}

/// An edge that is still waiting must not be pre-empted by a competing edge
/// that becomes eligible in the same frame: the whole frame's evidence is
/// known before anything commits.
#[test]
fn a_pending_edge_and_a_new_competing_edge_never_first_win() {
    let mut harness = TestHarness::new().with_windows(1).with_focused_window(0);
    harness.pump_frames(30);
    fixed_frames(&mut harness);
    let original = find_window_entity(0, harness.world());

    let at = Instant::now();
    half(&mut harness, TEST_WORKSPACE_ID, 0, false, at);
    half(&mut harness, TEST_WORKSPACE_ID, 1, true, at);
    harness.pump_frames(1);

    stage_successor(&mut harness, 1);
    stage_successor(&mut harness, 2);
    half(
        &mut harness,
        TEST_WORKSPACE_ID,
        2,
        true,
        at + Duration::from_millis(1),
    );
    harness.pump_frames(2);

    assert_eq!(
        find_window_entity(0, harness.world()),
        original,
        "the waiting edge must not win merely because it arrived first"
    );
    harness.pump_frames(20);
    assert_ne!(find_window_entity(1, harness.world()), original);
    assert_ne!(find_window_entity(2, harness.world()), original);
    assert_eq!(tracked_ids(&mut harness), vec![0, 1, 2]);
    assert_eq!(strip_len(&mut harness), 3);
}

/// A public `Event::SpaceChanged` in the same batch as raw halves is a whole
/// layout lifecycle change: every edge and half in flight is discarded, so the
/// halves cannot rebind anything however close together they arrived.
#[test]
fn a_public_space_changed_discards_halves_in_the_same_batch() {
    let mut harness = TestHarness::new().with_windows(1).with_focused_window(0);
    harness.pump_frames(30);
    fixed_frames(&mut harness);
    let original = find_window_entity(0, harness.world());
    stage_successor(&mut harness, 1);
    harness.pump_frames(1);
    withdrawn(&harness, 0);

    let at = Instant::now();
    half(&mut harness, TEST_WORKSPACE_ID, 0, false, at);
    half(
        &mut harness,
        TEST_WORKSPACE_ID,
        1,
        true,
        at + Duration::from_millis(1),
    );
    harness.world().write_message(Event::SpaceChanged);
    harness.pump_frames(20);

    assert_ne!(
        find_window_entity(1, harness.world()),
        original,
        "a whole-Space change must not leave a substitution edge behind"
    );
    assert_eq!(
        find_window_entity(0, harness.world()),
        original,
        "the existing window keeps its entity and column"
    );
    assert_eq!(tracked_ids(&mut harness), vec![0, 1]);
    assert_eq!(strip_len(&mut harness), 2);
}

/// The settling guard is measured against the change's own instant even when
/// intake reads the transition a frame late: a reset 300 ms in the past still
/// suppresses halves timestamped 50 ms after it, however stale the wall clock
/// makes them look.
#[test]
fn a_delayed_transition_still_suppresses_halves_timestamped_after_it() {
    let mut harness = TestHarness::new().with_windows(1).with_focused_window(0);
    harness.pump_frames(30);
    fixed_frames(&mut harness);
    let original = find_window_entity(0, harness.world());
    stage_successor(&mut harness, 1);
    harness.pump_frames(1);
    withdrawn(&harness, 0);

    let reset = ago(300);
    harness
        .world()
        .write_message(Event::SpaceTransitionObserved { at: reset });
    harness.pump_frames(1);
    half(
        &mut harness,
        TEST_WORKSPACE_ID,
        0,
        false,
        reset + Duration::from_millis(50),
    );
    half(
        &mut harness,
        TEST_WORKSPACE_ID,
        1,
        true,
        reset + Duration::from_millis(50),
    );
    harness.pump_frames(20);

    assert_eq!(
        find_window_entity(0, harness.world()),
        original,
        "the change's own burst must not rebind the tracked window"
    );
    assert_ne!(find_window_entity(1, harness.world()), original);
    assert_eq!(tracked_ids(&mut harness), vec![0, 1]);
    assert_eq!(strip_len(&mut harness), 2);
}

/// A source whose `Entity` was retired and whose native id was reused between
/// the leave and the join names no window Spool owns any more. The pair must
/// not bind the new identity to the successor.
#[test]
fn a_source_recycled_between_leave_and_join_never_binds() {
    let mut harness = TestHarness::new().with_windows(2).with_focused_window(0);
    harness.pump_frames(30);
    fixed_frames(&mut harness);
    let original = find_window_entity(0, harness.world());
    let successor = find_window_entity(1, harness.world());
    let frame = harness.mock_state.actual_window_frame(0).unwrap();

    let at = Instant::now();
    half(&mut harness, TEST_WORKSPACE_ID, 0, false, at);
    harness.pump_frames(1);
    harness.world().despawn(original);
    let replacement = harness
        .mock_state
        .spawn_window(TEST_PROCESS_ID, TEST_WORKSPACE_ID, 0, frame);
    harness
        .world()
        .trigger(SpawnWindowTrigger::new(vec![replacement]));
    half(
        &mut harness,
        TEST_WORKSPACE_ID,
        1,
        true,
        at + Duration::from_millis(1),
    );
    harness.pump_frames(20);

    assert_eq!(
        find_window_entity(1, harness.world()),
        successor,
        "the successor keeps its own window when the source identity is gone"
    );
    assert_ne!(
        find_window_entity(0, harness.world()),
        successor,
        "the reused native id is a new window, not the successor of the old one"
    );
}

/// Rapid native tab alternation: each round's own halves are consumed by that
/// round, so the entity survives A -> B -> A without a second column or a
/// duplicate admission.
#[test]
fn alternating_native_tabs_consume_each_rounds_halves() {
    let mut harness = TestHarness::new().with_windows(1).with_focused_window(0);
    harness.pump_frames(30);
    fixed_frames(&mut harness);
    let original = find_window_entity(0, harness.world());

    stage_successor(&mut harness, 1);
    harness.pump_frames(1);
    withdrawn(&harness, 0);
    let first = Instant::now();
    half(&mut harness, TEST_WORKSPACE_ID, 0, false, first);
    half(
        &mut harness,
        TEST_WORKSPACE_ID,
        1,
        true,
        first + Duration::from_millis(1),
    );
    harness.pump_frames(10);
    assert_eq!(find_window_entity(1, harness.world()), original);
    assert_eq!(tracked_ids(&mut harness), vec![1]);
    assert_eq!(strip_len(&mut harness), 1);

    stage_successor(&mut harness, 0);
    harness.pump_frames(1);
    withdrawn(&harness, 1);
    let second = Instant::now();
    half(&mut harness, TEST_WORKSPACE_ID, 1, false, second);
    half(
        &mut harness,
        TEST_WORKSPACE_ID,
        0,
        true,
        second + Duration::from_millis(1),
    );
    harness.pump_frames(10);
    assert_eq!(
        find_window_entity(0, harness.world()),
        original,
        "the second round rebinds the same entity rather than allocating a window"
    );
    assert_eq!(tracked_ids(&mut harness), vec![0]);
    assert_eq!(strip_len(&mut harness), 1);
}

/// A joining surface owned by another application is not a successor: a native
/// tab change never hands a window across applications, so it neither steals a
/// valid same-application handover nor makes it look ambiguous.
#[test]
fn a_foreign_application_join_cannot_steal_a_valid_handover() {
    const SECOND_PID: i32 = TEST_PROCESS_ID + 1;
    const SECOND_WINDOW: WinID = 10;
    let mut harness = TestHarness::new()
        .with_windows(1)
        .with_focused_window(0)
        .with_app(SECOND_PID, "test.second", "SecondApp", |app| {
            app.focused_window_id = Some(SECOND_WINDOW);
        })
        .with_app_window(SECOND_PID, SECOND_WINDOW, |_| {});
    harness.pump_frames(30);
    fixed_frames(&mut harness);
    let original = find_window_entity(0, harness.world());
    let foreign = find_window_entity(SECOND_WINDOW, harness.world());
    stage_successor(&mut harness, 1);
    harness.pump_frames(1);

    let at = Instant::now();
    withdrawn(&harness, 0);
    half(&mut harness, TEST_WORKSPACE_ID, 0, false, at);
    half(&mut harness, TEST_WORKSPACE_ID, 1, true, at);
    half(&mut harness, TEST_WORKSPACE_ID, SECOND_WINDOW, true, at);
    harness.pump_frames(20);

    assert_eq!(
        find_window_entity(1, harness.world()),
        original,
        "the same-application successor still takes the slot"
    );
    assert_eq!(
        find_window_entity(SECOND_WINDOW, harness.world()),
        foreign,
        "the other application's window keeps its own identity"
    );
    assert_eq!(tracked_ids(&mut harness), vec![1, SECOND_WINDOW]);
}

/// With no handover evidence at all, a staged surface is an ordinary new
/// window: the intake grace is a bound, not a timer that holds it forever.
#[test]
fn a_staged_surface_without_any_evidence_is_admitted_as_its_own_window() {
    let mut harness = TestHarness::new().with_windows(1).with_focused_window(0);
    harness.pump_frames(30);
    fixed_frames(&mut harness);
    let original = find_window_entity(0, harness.world());
    stage_successor(&mut harness, 1);
    harness.pump_frames(20);

    assert_eq!(
        find_window_entity(0, harness.world()),
        original,
        "ordinary admission must not disturb the existing window"
    );
    assert_ne!(find_window_entity(1, harness.world()), original);
    assert_eq!(tracked_ids(&mut harness), vec![0, 1]);
    assert_eq!(strip_len(&mut harness), 2);
}

/// The split-popup variant: an untracked popup's join and the tracked tab's
/// leave arrive on the first frame, and the real successor's join only on the
/// next, still within the pairing window of the leave.
///
/// Merely naming an unresolved candidate must not consume the leave — the popup
/// join is not admissible, so nothing is decided from it, and the leave stays
/// available for the join that actually pairs.
#[test]
fn a_split_popup_join_does_not_consume_the_leave_the_real_successor_needs() {
    let mut harness = TestHarness::new().with_windows(1).with_focused_window(0);
    harness.pump_frames(30);
    fixed_frames(&mut harness);
    let original = find_window_entity(0, harness.world());
    withdrawn(&harness, 0);

    let at = Instant::now();
    // Frame 1: an auxiliary surface joins beside the tracked tab's leave.
    half(&mut harness, TEST_WORKSPACE_ID, 999, true, at);
    half(&mut harness, TEST_WORKSPACE_ID, 0, false, at);
    harness.pump_frames(1);
    // Frame 2: the real successor joins, 1 ms after the leave by its own clock.
    stage_successor(&mut harness, 1);
    half(
        &mut harness,
        TEST_WORKSPACE_ID,
        1,
        true,
        at + Duration::from_millis(1),
    );
    harness.pump_frames(15);

    assert_eq!(
        find_window_entity(1, harness.world()),
        original,
        "the leave must still pair with the successor that arrived a frame later"
    );
    assert_eq!(
        tracked_ids(&mut harness),
        vec![1],
        "neither the popup nor the departed tab becomes a second layout window"
    );
    assert_eq!(strip_len(&mut harness), 1);
}

/// A membership change anywhere refuses the halves in flight everywhere.
///
/// A Space change whose identity Spool cannot attribute is exactly when the
/// joins and leaves it caused cannot be told apart from a substitution, so the
/// guard is global rather than per-Space: a Space 2 change suppresses a Space 1
/// pair that would otherwise have rebound.
#[test]
fn a_transition_for_another_space_still_suppresses_this_spaces_halves() {
    let other_space = TEST_WORKSPACE_ID + 1;
    let mut harness = TestHarness::new()
        .with_display(
            TEST_DISPLAY_ID,
            IRect::new(0, 0, TEST_DISPLAY_WIDTH, TEST_DISPLAY_HEIGHT),
            vec![TEST_WORKSPACE_ID, other_space],
        )
        .with_windows(1)
        .with_focused_window(0);
    harness.pump_frames(30);
    fixed_frames(&mut harness);
    let original = find_window_entity(0, harness.world());
    stage_successor(&mut harness, 1);
    harness.pump_frames(1);
    withdrawn(&harness, 0);

    let at = Instant::now();
    harness
        .world()
        .write_message(Event::SpaceTransitionObserved { at });
    half(&mut harness, TEST_WORKSPACE_ID, 0, false, at);
    half(
        &mut harness,
        TEST_WORKSPACE_ID,
        1,
        true,
        at + Duration::from_millis(1),
    );
    harness.pump_frames(20);

    assert_eq!(
        find_window_entity(0, harness.world()),
        original,
        "a change on another Space must not leave a substitution edge behind"
    );
    assert_ne!(find_window_entity(1, harness.world()), original);
    assert_eq!(tracked_ids(&mut harness), vec![0, 1]);
    assert_eq!(strip_len(&mut harness), 2);
}

/// A departure belonging to another application is not a competitor for this
/// one's successor, even when it is named first in the same batch.
///
/// Only the same-application edge is admissible, so the foreign departure must
/// neither win the slot nor make the real substitution look ambiguous and get
/// it refused.
#[test]
fn a_foreign_edge_does_not_shadow_the_committing_edge() {
    const FIRST_PID: i32 = TEST_PROCESS_ID + 7;
    const FIRST_WINDOW: WinID = 30;
    const SECOND_PID: i32 = TEST_PROCESS_ID + 9;
    const SECOND_WINDOW: WinID = 40;
    let mut harness = TestHarness::new()
        .with_windows(1)
        .with_focused_window(0)
        .with_app(FIRST_PID, "a.first", "FirstApp", |app| {
            app.focused_window_id = Some(FIRST_WINDOW);
        })
        .with_app_window(FIRST_PID, FIRST_WINDOW, |_| {})
        .with_app(SECOND_PID, "a.second", "SecondApp", |app| {
            app.focused_window_id = Some(SECOND_WINDOW);
        })
        .with_app_window(SECOND_PID, SECOND_WINDOW, |_| {});
    harness.pump_frames(30);
    fixed_frames(&mut harness);
    let original = find_window_entity(0, harness.world());
    let first = find_window_entity(FIRST_WINDOW, harness.world());
    let second = find_window_entity(SECOND_WINDOW, harness.world());
    stage_successor(&mut harness, 1);
    harness.pump_frames(1);
    withdrawn(&harness, 0);

    let at = Instant::now();
    // The foreign app's departure is named first in the batch.
    half(&mut harness, TEST_WORKSPACE_ID, FIRST_WINDOW, false, at);
    half(&mut harness, TEST_WORKSPACE_ID, 0, false, at);
    half(&mut harness, TEST_WORKSPACE_ID, 1, true, at);
    harness.pump_frames(30);

    assert_eq!(
        find_window_entity(1, harness.world()),
        original,
        "the same-app eligible edge must win despite the foreign edge coming first"
    );
    assert_eq!(find_window_entity(FIRST_WINDOW, harness.world()), first);
    assert_eq!(find_window_entity(SECOND_WINDOW, harness.world()), second);
}

/// A foreign surface is never held as a successor: it is not evidence worth
/// the edge TTL, only the ordinary intake grace.
///
/// The other application's new surface is admitted as its own window, and the
/// departure it was named beside keeps its entity untouched.
#[test]
fn a_foreign_staged_successor_admits_after_the_intake_grace() {
    const FOREIGN_PID: i32 = TEST_PROCESS_ID + 11;
    const FOREIGN_TRACKED: WinID = 60;
    let mut harness = TestHarness::new()
        .with_windows(1)
        .with_focused_window(0)
        .with_app(FOREIGN_PID, "a.foreign", "ForeignApp", |app| {
            app.focused_window_id = Some(FOREIGN_TRACKED);
        })
        .with_app_window(FOREIGN_PID, FOREIGN_TRACKED, |_| {});
    harness.pump_frames(30);
    fixed_frames(&mut harness);
    let original = find_window_entity(0, harness.world());
    // The foreign application surfaces a SECOND window; having a tracked window
    // already, its new surface is staged at intake rather than admitted.
    let frame = harness.mock_state.actual_window_frame(0).unwrap();
    let foreign = harness
        .mock_state
        .spawn_window(FOREIGN_PID, TEST_WORKSPACE_ID, 50, frame);
    harness
        .world()
        .trigger(SpawnWindowTrigger::new(vec![foreign]));
    harness.pump_frames(1);

    // The tracked leave is named beside a join that belongs to another app.
    let at = Instant::now();
    half(&mut harness, TEST_WORKSPACE_ID, 0, false, at);
    half(&mut harness, TEST_WORKSPACE_ID, 50, true, at);
    // 12 frames at 16 ms is past the 100 ms intake grace, far inside the 2 s
    // edge TTL: an ineligible successor is not evidence worth holding.
    harness.pump_frames(12);

    assert_ne!(
        find_window_entity(50, harness.world()),
        original,
        "a foreign surface never continues this departure"
    );
    assert_eq!(
        find_window_entity(0, harness.world()),
        original,
        "the tracked window is untouched"
    );
    assert_eq!(
        tracked_ids(&mut harness),
        vec![0, 50, 60],
        "the foreign surface is admitted as its own window, not held"
    );
}

/// A whole-Space change and a transition in the same batch must not lose the
/// reset's instant on the way to the lifecycle early return.
///
/// The public `Event::SpaceChanged` discards every edge and half in flight, so
/// the transition beside it is the only thing left to refuse the burst it
/// caused — and it has to survive that discard to do so.
#[test]
fn a_reset_beside_a_space_changed_survives_the_lifecycle_discard() {
    let mut harness = TestHarness::new().with_windows(1).with_focused_window(0);
    harness.pump_frames(30);
    fixed_frames(&mut harness);
    let original = find_window_entity(0, harness.world());
    stage_successor(&mut harness, 1);
    harness.pump_frames(1);

    let reset = ago(300);
    harness.world().write_message(Event::SpaceChanged);
    harness
        .world()
        .write_message(Event::SpaceTransitionObserved { at: reset });
    harness.pump_frames(1);

    // The change's own burst arrives on the next frame, 50 ms after the reset
    // by the callbacks' own clocks.
    half(
        &mut harness,
        TEST_WORKSPACE_ID,
        0,
        false,
        reset + Duration::from_millis(50),
    );
    half(
        &mut harness,
        TEST_WORKSPACE_ID,
        1,
        true,
        reset + Duration::from_millis(50),
    );
    harness.pump_frames(20);

    assert_eq!(
        find_window_entity(0, harness.world()),
        original,
        "the discarded batch must not have dropped the reset that suppresses its burst"
    );
    assert_ne!(
        find_window_entity(1, harness.world()),
        original,
        "the surface is admitted independently instead"
    );
    assert_eq!(tracked_ids(&mut harness), vec![0, 1]);
    assert_eq!(strip_len(&mut harness), 2);
}
