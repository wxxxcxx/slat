use super::handover::{
    HANDOVER_PAIRING_WINDOW, SPACE_SWITCH_SUPPRESSION_WINDOW, SpaceHandover, SpaceHandoverTracker,
};
use slat_platform_api::legacy::{ProcessId, SpaceId, SurfaceId, WindowId};
use std::time::{Duration, Instant};

fn surface(id: u32) -> SurfaceId {
    WindowId(id)
}

const SPACE: SpaceId = SpaceId(7);
const PID: ProcessId = ProcessId(9);

#[test]
fn leave_then_join_within_window_pairs_in_either_arrival_order() {
    let t0 = Instant::now();
    let mut tracker = SpaceHandoverTracker::new();
    assert_eq!(tracker.record_leave(SPACE, PID, surface(1), t0), None);
    let paired = tracker.record_join(SPACE, PID, surface(3), t0 + Duration::from_millis(40));
    assert_eq!(
        paired,
        Some(SpaceHandover {
            space: SPACE,
            pid: PID,
            from: surface(1),
            to: surface(3),
        })
    );

    let mut reversed = SpaceHandoverTracker::new();
    assert_eq!(reversed.record_join(SPACE, PID, surface(3), t0), None);
    let paired = reversed.record_leave(SPACE, PID, surface(1), t0 + Duration::from_millis(20));
    assert_eq!(
        paired,
        Some(SpaceHandover {
            space: SPACE,
            pid: PID,
            from: surface(1),
            to: surface(3),
        })
    );
}

#[test]
fn events_older_than_the_pairing_window_are_abandoned() {
    let t0 = Instant::now();
    let mut tracker = SpaceHandoverTracker::new();
    let late = HANDOVER_PAIRING_WINDOW + Duration::from_millis(1);
    assert_eq!(tracker.record_leave(SPACE, PID, surface(1), t0), None);
    assert_eq!(tracker.record_join(SPACE, PID, surface(3), t0 + late), None);
    // The expired leave is gone; the join stays pending and pairs with a
    // fresh leave inside its own window.
    assert_eq!(
        tracker.record_leave(
            SPACE,
            PID,
            surface(1),
            t0 + late + Duration::from_millis(10)
        ),
        Some(SpaceHandover {
            space: SPACE,
            pid: PID,
            from: surface(1),
            to: surface(3),
        })
    );
}

#[test]
fn purge_expired_drops_stale_halves() {
    let t0 = Instant::now();
    let mut tracker = SpaceHandoverTracker::new();
    tracker.record_leave(SPACE, PID, surface(1), t0);
    tracker.purge_expired(t0 + HANDOVER_PAIRING_WINDOW + Duration::from_millis(5));
    assert_eq!(
        tracker.record_join(SPACE, PID, surface(3), t0 + Duration::from_millis(30)),
        None,
        "purged leave cannot pair with a late join"
    );
}

#[test]
fn multiple_matching_candidates_abandon_the_pairing() {
    let t0 = Instant::now();
    let mut tracker = SpaceHandoverTracker::new();
    tracker.record_leave(SPACE, PID, surface(1), t0);
    tracker.record_leave(SPACE, PID, surface(2), t0 + Duration::from_millis(5));
    assert_eq!(
        tracker.record_join(SPACE, PID, surface(3), t0 + Duration::from_millis(10)),
        None
    );
    // The ambiguous bucket was cleared, so a later join cannot pair with the
    // abandoned leaves.
    assert_eq!(
        tracker.record_join(SPACE, PID, surface(4), t0 + Duration::from_millis(20)),
        None
    );
    // A fresh unambiguous leave can pair again.
    assert_eq!(
        tracker.record_leave(SPACE, PID, surface(5), t0 + Duration::from_millis(30)),
        Some(SpaceHandover {
            space: SPACE,
            pid: PID,
            from: surface(5),
            to: surface(4),
        })
    );
}

#[test]
fn different_space_or_pid_or_same_surface_never_pairs() {
    let t0 = Instant::now();
    let mut tracker = SpaceHandoverTracker::new();
    tracker.record_leave(SPACE, PID, surface(1), t0);
    assert_eq!(tracker.record_join(SpaceId(8), PID, surface(3), t0), None);
    assert_eq!(
        tracker.record_join(SPACE, ProcessId(10), surface(3), t0),
        None
    );
    assert_eq!(tracker.record_join(SPACE, PID, surface(1), t0), None);
}

#[test]
fn space_switch_suppresses_pairing_for_the_protection_window() {
    let t0 = Instant::now();
    let mut tracker = SpaceHandoverTracker::new();
    tracker.note_space_switch(t0);
    assert_eq!(
        tracker.record_leave(SPACE, PID, surface(1), t0 + Duration::from_millis(10)),
        None
    );
    assert_eq!(
        tracker.record_join(SPACE, PID, surface(3), t0 + Duration::from_millis(11)),
        None
    );
    let after = t0 + SPACE_SWITCH_SUPPRESSION_WINDOW + Duration::from_millis(1);
    assert_eq!(tracker.record_leave(SPACE, PID, surface(1), after), None);
    assert_eq!(
        tracker.record_join(SPACE, PID, surface(3), after + Duration::from_millis(10)),
        Some(SpaceHandover {
            space: SPACE,
            pid: PID,
            from: surface(1),
            to: surface(3),
        })
    );
}

#[test]
fn note_space_switch_clears_pending_halves() {
    let t0 = Instant::now();
    let mut tracker = SpaceHandoverTracker::new();
    tracker.record_leave(SPACE, PID, surface(1), t0);
    tracker.note_space_switch(t0 + Duration::from_millis(5));
    let after = t0 + SPACE_SWITCH_SUPPRESSION_WINDOW + Duration::from_millis(10);
    assert_eq!(tracker.record_join(SPACE, PID, surface(3), after), None);
    assert_eq!(tracker.record_join(SPACE, PID, surface(4), after), None);
}
