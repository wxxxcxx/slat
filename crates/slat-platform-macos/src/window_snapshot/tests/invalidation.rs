use super::super::{InvalidationScope, SnapshotCacheState};
use super::support::{publish_generation, snapshot, two_window_generation};
use slat_platform_api::legacy::{ProcessId, ReadError, WindowId};

#[test]
fn invalidation_rejects_the_published_snapshot_until_refresh() {
    let mut state = SnapshotCacheState::default();
    assert!(state.prepare().is_none());
    let request = state.next_refresh().expect("refresh is in flight");
    assert!(state.publish(request, snapshot()));

    state.invalidate(InvalidationScope::Inventory);
    assert!(matches!(state.current(), Err(ReadError::Unavailable(_))));
    let scheduled = state
        .next_refresh()
        .expect("invalidation immediately schedules a refresh");
    assert_eq!(scheduled.invalidation_epoch, 1);
    assert!(state.prepare().is_none());
    let refresh = state.next_refresh().expect("invalidation keeps refresh");
    assert_eq!(refresh.id, scheduled.id);
    assert!(state.publish(refresh, snapshot()));
    let current = state.current().expect("refreshed snapshot is readable");
    assert_eq!(current.request_id, refresh.id);
    assert_eq!(current.invalidation_epoch, 1);
}

/// An *inventory* change still refuses the in-flight pass: its window list
/// may no longer describe the system.
#[test]
fn invalidation_during_capture_discards_the_result_and_refreshes_again() {
    let mut state = SnapshotCacheState::default();
    assert!(state.prepare().is_none());
    let request = state.next_refresh().expect("refresh is in flight");
    state.invalidate(InvalidationScope::Inventory);

    assert!(!state.publish(request, snapshot()));
    state.abandon_stale_refresh();
    let refresh = state.next_refresh().expect("new refresh is in flight");
    assert_eq!(refresh.invalidation_epoch, 1);
    assert!(state.publish(refresh, snapshot()));
    assert!(state.current().is_ok());
}

/// A window that moved while the pass ran says nothing about the other
/// windows: the pass publishes and only that window's read is retired, so
/// it keeps its previous retained fact instead of reaching layout as a
/// current one (ADR-0034).
#[test]
fn a_window_invalidation_during_capture_publishes_and_retires_only_that_window() {
    let mut state = SnapshotCacheState::default();
    assert!(state.prepare().is_none());
    let request = state.next_refresh().expect("refresh is in flight");
    state.invalidate(InvalidationScope::Window(WindowId(7)));

    assert!(
        state.publish(request, two_window_generation()),
        "a fact-scoped change must not throw away the whole generation"
    );
    let published = state.snapshot.clone().expect("published");
    assert!(
        !published.facts_by_window.contains_key(&WindowId(7)),
        "the window that changed is no longer a current fact"
    );
    assert!(
        published.facts_by_window.contains_key(&WindowId(8)),
        "an untouched window keeps its current fact"
    );
    assert!(state.current().is_ok());
}

/// The published generation stays readable: the retired window is missing
/// a *current* fact, not the whole inventory.
/// The generation that retires a fact must schedule the one that reads it
/// again; a command reader never calls `prepare` and would otherwise keep
/// the retired fact forever on a quiet desktop.
#[test]
fn a_generation_that_retires_a_fact_schedules_the_next_read() {
    let mut state = SnapshotCacheState::default();
    assert!(state.prepare().is_none());
    let request = state.next_refresh().expect("refresh is in flight");
    state.invalidate(InvalidationScope::Window(WindowId(7)));

    assert!(state.publish(request, two_window_generation()));
    assert!(
        state.next_refresh().is_some(),
        "the retired window still needs a current fact"
    );
}

#[test]
fn a_window_invalidation_does_not_make_the_published_generation_unreadable() {
    let mut state = SnapshotCacheState::default();
    let first = publish_generation(&mut state, two_window_generation());
    state.invalidate(InvalidationScope::Window(WindowId(7)));
    let current = state
        .current()
        .expect("a window-scoped change does not invalidate the inventory");
    assert_eq!(current.request_id, first.id);
}

#[test]
fn an_application_invalidation_retires_only_that_applications_windows() {
    let mut state = SnapshotCacheState::default();
    assert!(state.prepare().is_none());
    let request = state.next_refresh().expect("refresh is in flight");
    state.invalidate(InvalidationScope::Application(ProcessId(1)));

    assert!(state.publish(request, two_window_generation()));
    let published = state.snapshot.clone().expect("published");
    assert!(!published.facts_by_window.contains_key(&WindowId(7)));
    assert!(published.facts_by_window.contains_key(&WindowId(8)));
}

/// A fact read *after* the change is newer than it, so it stays current:
/// only reads that started before the change are retired.
#[test]
fn a_fact_read_after_the_invalidation_stays_current() {
    let mut state = SnapshotCacheState::default();
    assert!(state.prepare().is_none());
    let request = state.next_refresh().expect("refresh is in flight");
    state.invalidate(InvalidationScope::Window(WindowId(7)));
    let mut snapshot = two_window_generation();
    snapshot.facts_read_seq.insert(WindowId(7), 1);

    assert!(state.publish(request, snapshot));
    let published = state.snapshot.clone().expect("published");
    assert!(published.facts_by_window.contains_key(&WindowId(7)));
}

/// The reported failure: a change storm arriving faster than one capture
/// used to make every generation stale, so nothing was ever published.
/// Scoped changes now retire the affected window and let each pass through.
#[test]
fn a_scoped_invalidation_storm_still_publishes_every_generation() {
    let mut state = SnapshotCacheState::default();
    for _ in 0..20 {
        assert!(state.prepare().is_none());
        let request = state.next_refresh().expect("refresh is in flight");
        // An event lands while the pass is running.
        state.invalidate(InvalidationScope::Window(WindowId(7)));
        assert!(
            state.publish(request, two_window_generation()),
            "each pass publishes instead of being discarded"
        );
        state.consume();
    }
    assert!(state.current().is_ok());
}
