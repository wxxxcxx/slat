#[cfg(debug_assertions)]
use super::super::{CAPTURE_STALL_ENV, system_probe_capture_stall};
use super::super::{
    FocusedWindowSnapshot, InvalidationScope, RecentWindowFact, SharedCache, SnapshotCacheState,
    WindowSnapshot, WindowSnapshotCache, focused_snapshot,
};
use super::support::{
    focused_window, retained_focus_id, retained_focused, snapshot, snapshot_with_focused,
    snapshot_with_recent_fact,
};
use slat_platform_api::legacy::{
    ProcessId, ReadError, RecentWindowSnapshot, WindowFactAge, WindowId,
};

/// The real-machine stuck-snapshot case has no on-demand reproduction, so
/// the probe needs this seam. It must stay bounded: a debug daemon that
/// wedges on a mistyped value would look like the bug it measures.
#[cfg(debug_assertions)]
#[test]
fn the_capture_stall_seam_is_explicit_and_bounded() {
    // SAFETY: this test only writes the one variable it reads, and no other
    // test in this binary reads it.
    unsafe {
        std::env::set_var(CAPTURE_STALL_ENV, "1200");
    }
    assert_eq!(
        system_probe_capture_stall(),
        Some(std::time::Duration::from_millis(1200))
    );
    for invalid in ["", "0", "5001", "-5", "1.5", "soon"] {
        // SAFETY: see above.
        unsafe {
            std::env::set_var(CAPTURE_STALL_ENV, invalid);
        }
        assert_eq!(system_probe_capture_stall(), None, "{invalid:?}");
    }
    // SAFETY: see above.
    unsafe {
        std::env::remove_var(CAPTURE_STALL_ENV);
    }
    assert_eq!(system_probe_capture_stall(), None);
}

/// The window identity and its AX facts are separate reads. A host whose
/// AX can name the focused window but not read one of its attributes must
/// still yield that window, or focus adoption freezes on the old owner.
#[test]
fn an_unreadable_focused_window_fact_keeps_the_window_identity() {
    let focused = focused_snapshot(
        WindowId(74),
        ProcessId(1019),
        Err(ReadError::Timeout("AX attribute AXTitle".into())),
    );
    assert_eq!(focused.window_id, WindowId(74));
    assert_eq!(focused.pid, ProcessId(1019));
    assert_eq!(
        focused.facts.frame, None,
        "unknown geometry must stay unknown, not be invented"
    );
}

/// The event-time reader (`ApplicationActivated`) and the notification
/// reader (`AXFocusedWindowChanged`) share one retained slot. The one that
/// *started* its AX read later owns the answer, even when the older read
/// finishes last: writing back a result must not resurrect what the user
/// already moved away from.
#[test]
fn an_older_focus_read_cannot_replace_a_newer_retained_fact() {
    let mut state = SnapshotCacheState::default();
    let older = state.reserve_focus_read_seq();
    let newer = state.reserve_focus_read_seq();

    // The newer read finishes first and is adopted.
    state.replace_recent_focused(Some(retained_focused(WindowId(9))), newer);
    // The older read finishes last; its answer is stale and must be
    // discarded, not written back.
    state.replace_recent_focused(Some(retained_focused(WindowId(7))), older);
    assert_eq!(
        retained_focus_id(&state),
        Some(WindowId(9)),
        "the late write from the older read must not undo the newer focus fact"
    );
}

/// When the reads complete in the order they started, each newer read
/// still wins — the gate must not turn into "first write sticks".
#[test]
fn a_newer_focus_read_replaces_the_retained_fact() {
    let mut state = SnapshotCacheState::default();
    let older = state.reserve_focus_read_seq();
    state.replace_recent_focused(Some(retained_focused(WindowId(7))), older);
    let newer = state.reserve_focus_read_seq();
    state.replace_recent_focused(Some(retained_focused(WindowId(9))), newer);
    assert_eq!(retained_focus_id(&state), Some(WindowId(9)));
}

/// `Ok(None)` means "no application holds focus" and clears the retained
/// fact — but only when it comes from a read at least as new as the one
/// the retained fact came from.
#[test]
fn an_older_empty_focus_read_cannot_clear_a_newer_retained_fact() {
    let mut state = SnapshotCacheState::default();
    let older = state.reserve_focus_read_seq();
    let newer = state.reserve_focus_read_seq();
    state.replace_focused(Ok(Some(focused_window(WindowId(9)))), newer);
    state.replace_focused(Ok(None), older);
    assert_eq!(
        retained_focus_id(&state),
        Some(WindowId(9)),
        "a stale empty read must not erase a newer focus fact"
    );

    let current = state.reserve_focus_read_seq();
    state.replace_focused(Ok(None), current);
    assert_eq!(
        retained_focus_id(&state),
        None,
        "an empty read at least as new as the retained fact clears it"
    );
}

/// The engine loop re-reads the retained focus fact on every tick while a
/// snapshot generation is pending. A synchronous read (the
/// `ApplicationActivated` fast path) must be able to replace that fact, or
/// the loop re-adopts the previous application and undoes the live answer.
#[test]
fn a_live_focus_read_replaces_the_retained_fact_while_a_generation_is_pending() {
    let mut state = SnapshotCacheState::default();
    assert!(state.prepare().is_none());
    let request = state.next_refresh().expect("refresh is in flight");
    assert!(state.publish(request, snapshot_with_focused(WindowId(7))));
    state.consume();
    assert_eq!(
        state
            .recent_focused_window()
            .map(|focused| focused.window.id),
        Some(WindowId(7)),
        "a published generation seeds the retained focus fact"
    );

    // The next generation is not ready yet.
    assert!(state.prepare().is_none());
    let seq = state.reserve_focus_read_seq();
    state.replace_recent_focused(Some(retained_focused(WindowId(9))), seq);
    assert_eq!(
        state
            .recent_focused_window()
            .map(|focused| focused.window.id),
        Some(WindowId(9)),
        "the live read must win over the older published fact"
    );
}

#[test]
fn a_denied_capture_surfaces_as_a_global_accessibility_error() {
    let snapshot = std::sync::Arc::new(WindowSnapshot::failed(ReadError::AccessibilityDenied));
    assert_eq!(
        snapshot.as_result().unwrap_err(),
        ReadError::AccessibilityDenied,
        "the process losing Accessibility must still fail the whole read"
    );
}

#[test]
fn prepare_consumes_one_generation_then_requests_the_next() {
    let mut state = SnapshotCacheState::default();
    assert!(state.prepare().is_none());
    let request = state.next_refresh().expect("refresh is in flight");
    assert!(state.publish(request, snapshot()));
    let prepared = state.prepare().expect("fresh snapshot is ready");
    assert_eq!(prepared.request_id, request.id);
    assert_eq!(prepared.invalidation_epoch, 0);
    state.consume();
    assert!(state.prepare().is_none());
    assert_ne!(
        state.next_refresh().map(|request| request.id),
        Some(request.id)
    );
}

#[test]
fn recent_window_fact_survives_snapshot_invalidation() {
    let mut state = SnapshotCacheState::default();
    assert!(state.prepare().is_none());
    let request = state.next_refresh().expect("refresh is in flight");
    assert!(state.publish(
        request,
        snapshot_with_recent_fact(
            WindowId(7),
            slat_platform_api::legacy::Rect::new(10.0, 20.0, 30.0, 40.0),
            true
        )
    ));
    state.invalidate(InvalidationScope::Inventory);
    assert_eq!(
        state.recent_window_fact(WindowId(7)),
        Some(RecentWindowFact {
            frame: Some(slat_platform_api::legacy::Rect::new(10.0, 20.0, 30.0, 40.0)),
            is_full_screen: true,
            snapshot: RecentWindowSnapshot {
                pid: ProcessId(1),
                app_name: None,
                title: None,
                frame: Some(slat_platform_api::legacy::Rect::new(10.0, 20.0, 30.0, 40.0)),
                is_on_screen: true,
                is_minimized: false,
                is_hidden: false,
                facts_age: WindowFactAge::Current {
                    generation: request.id,
                },
            },
        }),
        "the last known per-window fact must remain readable after invalidation"
    );
    assert!(matches!(state.current(), Err(ReadError::Unavailable(_))));
}

#[test]
fn recent_window_fact_uses_the_latest_published_generation() {
    let mut state = SnapshotCacheState::default();
    assert!(state.prepare().is_none());
    let first = state.next_refresh().expect("refresh is in flight");
    assert!(state.publish(
        first,
        snapshot_with_recent_fact(
            WindowId(7),
            slat_platform_api::legacy::Rect::new(10.0, 20.0, 30.0, 40.0),
            true
        )
    ));
    state.consume();
    assert!(state.prepare().is_none());
    let second = state.next_refresh().expect("refresh is in flight");
    assert!(state.publish(
        second,
        snapshot_with_recent_fact(
            WindowId(7),
            slat_platform_api::legacy::Rect::new(50.0, 60.0, 70.0, 80.0),
            false
        )
    ));
    assert_eq!(
        state.recent_window_fact(WindowId(7)),
        Some(RecentWindowFact {
            frame: Some(slat_platform_api::legacy::Rect::new(50.0, 60.0, 70.0, 80.0)),
            is_full_screen: false,
            snapshot: RecentWindowSnapshot {
                pid: ProcessId(1),
                app_name: None,
                title: None,
                frame: Some(slat_platform_api::legacy::Rect::new(50.0, 60.0, 70.0, 80.0)),
                is_on_screen: true,
                is_minimized: false,
                is_hidden: false,
                facts_age: WindowFactAge::Current {
                    generation: second.id,
                },
            },
        }),
        "a newer published generation must replace the remembered fact"
    );
}

#[test]
fn recent_window_fact_is_unknown_before_any_snapshot() {
    let state = SnapshotCacheState::default();
    assert_eq!(state.recent_window_fact(WindowId(7)), None);
}

#[test]
fn focused_fact_refresh_does_not_require_a_full_snapshot_generation() {
    let mut state = SnapshotCacheState::default();
    let seq = state.reserve_focus_read_seq();
    state.replace_focused(
        Ok(Some(FocusedWindowSnapshot {
            window_id: WindowId(8),
            pid: ProcessId(2),
            facts: crate::accessibility::AXWindowFacts {
                frame: Some(slat_platform_api::legacy::Rect::new(10.0, 20.0, 30.0, 40.0)),
                ..Default::default()
            },
        })),
        seq,
    );
    let focused = state.recent_focused_window().expect("focused fact");
    assert_eq!(focused.window.id, WindowId(8));
    assert_eq!(
        focused.facts.frame,
        Some(slat_platform_api::legacy::Rect::new(10.0, 20.0, 30.0, 40.0))
    );
    assert!(
        state.next_refresh().is_none(),
        "an explicit focused refresh must not enqueue a full snapshot generation"
    );
}

#[test]
fn focused_fact_refresh_keeps_the_last_known_focus_when_capture_fails() {
    let mut state = SnapshotCacheState::default();
    let seq = state.reserve_focus_read_seq();
    state.replace_focused(
        Ok(Some(FocusedWindowSnapshot {
            window_id: WindowId(8),
            pid: ProcessId(2),
            facts: crate::accessibility::AXWindowFacts::default(),
        })),
        seq,
    );
    let failed = state.reserve_focus_read_seq();
    state.replace_focused(
        Err(ReadError::Unavailable("synthetic refusal".into())),
        failed,
    );
    assert_eq!(
        state
            .recent_focused_window()
            .map(|focused| focused.window.id),
        Some(WindowId(8)),
        "a failed focused refresh must not erase a usable prior fact"
    );
}

#[test]
fn focused_fact_invalidation_keeps_the_last_known_focus() {
    let mut state = SnapshotCacheState::default();
    let seq = state.reserve_focus_read_seq();
    state.replace_focused(
        Ok(Some(FocusedWindowSnapshot {
            window_id: WindowId(8),
            pid: ProcessId(2),
            facts: crate::accessibility::AXWindowFacts::default(),
        })),
        seq,
    );
    state.invalidate(InvalidationScope::Inventory);
    assert_eq!(
        state
            .recent_focused_window()
            .map(|focused| focused.window.id),
        Some(WindowId(8)),
        "snapshot invalidation must not erase the background focused fact"
    );
}

#[test]
fn failed_capture_surfaces_once_then_retries_on_next_prepare() {
    let mut state = SnapshotCacheState::default();
    assert!(state.prepare().is_none());
    let request = state.next_refresh().expect("refresh is in flight");
    assert!(state.publish(
        request,
        WindowSnapshot::failed(ReadError::Timeout("AXWindows".into()))
    ));

    assert!(matches!(state.current(), Err(ReadError::Timeout(_))));
    assert!(state.prepare().is_some());
    state.consume();
    assert!(state.prepare().is_none());
    let next = state.next_refresh().expect("next refresh scheduled");
    assert!(next.id > request.id);
}

#[test]
fn prepare_pins_snapshot_across_mid_reconcile_invalidation_until_commit() {
    let cache = WindowSnapshotCache {
        shared: std::sync::Arc::new(SharedCache {
            state: std::sync::Mutex::new(SnapshotCacheState::default()),
            ready: std::sync::Condvar::new(),
        }),
    };
    assert!(!cache.prepare());
    let request = {
        let state = cache.shared.state.lock().expect("lock");
        state.next_refresh().expect("refresh scheduled")
    };
    assert!(
        cache
            .shared
            .state
            .lock()
            .expect("lock")
            .publish(request, snapshot())
    );

    assert!(cache.prepare());
    cache.invalidate(InvalidationScope::Inventory);
    assert!(
        cache.current().is_ok(),
        "pinned snapshot remains valid for the current reconcile pass"
    );
    cache.commit();
    assert!(
        matches!(cache.current(), Err(ReadError::Unavailable(_))),
        "after commit, subsequent reads observe the invalidation"
    );
}
