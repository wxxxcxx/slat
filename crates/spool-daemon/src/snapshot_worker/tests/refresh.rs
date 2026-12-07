use super::super::{
    RefreshTarget, ResizeCompletion, SnapshotWorkerEvent, finish_resize, refresh_target,
};
use super::support::{Desktop, Diagnostics, Shot, live, screenshot};
use spool_domain::{CaptureFailure, DiagnosticLevel, Rect, Size, WindowId};
use std::cell::RefCell;
use std::time::{Duration, Instant};

#[test]
fn a_ratio_change_requests_a_main_thread_resize_before_capture() {
    let desktop = Desktop {
        live: live(Rect::new(1919.0, 1079.0, 800.0, 400.0)),
    };
    let capture = Shot {
        outcome: Ok(screenshot()),
        captures: RefCell::new(0),
    };
    let diagnostics = Diagnostics::default();
    let mut target = RefreshTarget::new(
        WindowId(7),
        Rect::new(100.0, 100.0, 400.0, 200.0),
        1,
        Size::new(800.0, 400.0),
    );

    let event = refresh_target(&mut target, &desktop, &capture, &diagnostics);

    assert!(matches!(
        event,
        Some(SnapshotWorkerEvent::ResizeRequest {
            ref frame,
            generation: 1,
            ..
        }) if *frame == Rect::new(1919.0, 1079.0, 800.0, 400.0)
    ));
    assert_eq!(*capture.captures.borrow(), 0);
    assert_eq!(target.last_captured_ratio, None);

    let event = finish_resize(
        &mut target,
        ResizeCompletion::Completed,
        &capture,
        &diagnostics,
    );
    assert!(matches!(event, Some(SnapshotWorkerEvent::Ready { .. })));
    assert_eq!(*capture.captures.borrow(), 1);
    assert_eq!(target.last_captured_ratio, Some(2.0));
}

#[test]
fn permission_denial_is_distinguishable_and_does_not_update_the_captured_ratio() {
    let desktop = Desktop {
        live: live(Rect::new(1919.0, 1079.0, 800.0, 400.0)),
    };
    let capture = Shot {
        outcome: Err(CaptureFailure::PermissionDenied),
        captures: RefCell::new(0),
    };
    let diagnostics = Diagnostics::default();
    let mut target = RefreshTarget::new(
        WindowId(7),
        Rect::new(100.0, 100.0, 400.0, 200.0),
        1,
        Size::new(800.0, 400.0),
    );

    let event = refresh_target(&mut target, &desktop, &capture, &diagnostics);

    assert!(matches!(
        event,
        Some(SnapshotWorkerEvent::ResizeRequest { .. })
    ));
    let event = finish_resize(
        &mut target,
        ResizeCompletion::Completed,
        &capture,
        &diagnostics,
    );
    assert!(matches!(
        event,
        Some(SnapshotWorkerEvent::PermissionDenied { generation: 1, .. })
    ));
    assert_eq!(target.last_captured_ratio, None);
    let events = diagnostics.events.borrow();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].level, DiagnosticLevel::Error);
    assert!(events[0].message.contains("Screen Recording"));
}

#[test]
fn an_unchanged_ratio_does_not_resize_the_parked_window_again() {
    let desktop = Desktop {
        live: live(Rect::new(1919.0, 1079.0, 800.0, 400.0)),
    };
    let capture = Shot {
        outcome: Ok(screenshot()),
        captures: RefCell::new(0),
    };
    let diagnostics = Diagnostics::default();
    let mut target = RefreshTarget::new(
        WindowId(7),
        Rect::new(100.0, 100.0, 400.0, 200.0),
        1,
        Size::new(800.0, 400.0),
    );
    let first = refresh_target(&mut target, &desktop, &capture, &diagnostics);
    assert!(matches!(
        first,
        Some(SnapshotWorkerEvent::ResizeRequest { .. })
    ));
    assert_eq!(*capture.captures.borrow(), 0);

    finish_resize(
        &mut target,
        ResizeCompletion::Completed,
        &capture,
        &diagnostics,
    );
    let second = refresh_target(&mut target, &desktop, &capture, &diagnostics);

    assert!(matches!(second, Some(SnapshotWorkerEvent::Ready { .. })));
    assert_eq!(*capture.captures.borrow(), 2);
}

#[test]
fn a_deferred_resize_keeps_the_old_ratio_and_asks_again_on_the_next_refresh() {
    let desktop = Desktop {
        live: live(Rect::new(1919.0, 1079.0, 800.0, 400.0)),
    };
    let capture = Shot {
        outcome: Ok(screenshot()),
        captures: RefCell::new(0),
    };
    let diagnostics = Diagnostics::default();
    let mut target = RefreshTarget::new(
        WindowId(7),
        Rect::new(100.0, 100.0, 400.0, 200.0),
        1,
        Size::new(800.0, 400.0),
    );

    let first = refresh_target(&mut target, &desktop, &capture, &diagnostics);
    assert!(matches!(
        first,
        Some(SnapshotWorkerEvent::ResizeRequest { .. })
    ));
    let inflight = refresh_target(&mut target, &desktop, &capture, &diagnostics);
    assert!(
        inflight.is_none(),
        "an in-flight resize gates capture until the loop answers it"
    );
    assert_eq!(
        *capture.captures.borrow(),
        0,
        "no capture while the resize request is still open"
    );

    // The animation suppresses the resize (ADR-0041), so the first
    // deferral of an uncaptured window captures the old-ratio frame — the
    // new stand-in shows a stretched screenshot instead of blank glass.
    let deferred = finish_resize(
        &mut target,
        ResizeCompletion::Deferred,
        &capture,
        &diagnostics,
    );

    assert!(
        matches!(
            deferred,
            Some(SnapshotWorkerEvent::Ready { generation: 1, .. })
        ),
        "the first deferral of a never-captured window yields the old-ratio frame"
    );
    assert_eq!(
        target.resized_ratio, None,
        "a skipped write is not a reached ratio"
    );
    assert!(
        !target.resize_requested,
        "clearing the flag leaves the next refresh free to ask again"
    );
    assert_eq!(
        *capture.captures.borrow(),
        1,
        "exactly one old-ratio capture follows the first deferral"
    );
    assert!(
        diagnostics.events.borrow().iter().any(|event| {
            event.level == DiagnosticLevel::Info
                && event.message.contains("resize deferred")
                && event.fields.get("window").map(String::as_str) == Some("7")
        }),
        "a deferred resize is recorded instead of being swallowed as success"
    );

    let retried = refresh_target(&mut target, &desktop, &capture, &diagnostics);
    assert!(
        matches!(
            retried,
            Some(SnapshotWorkerEvent::ResizeRequest { generation: 1, .. })
        ),
        "the next refresh re-requests the resize this generation skipped"
    );
    let deferred_again = finish_resize(
        &mut target,
        ResizeCompletion::Deferred,
        &capture,
        &diagnostics,
    );
    assert!(
        deferred_again.is_none(),
        "later deferrals do not keep recapturing; the next refresh retries the resize"
    );
    assert_eq!(
        *capture.captures.borrow(),
        1,
        "the deferral episode leaves one old-ratio frame, however many deferrals it spans"
    );
    assert_eq!(
        diagnostics
            .events
            .borrow()
            .iter()
            .filter(|event| event.message.contains("resize deferred"))
            .count(),
        1,
        "one deferral episode leaves one record, however many refreshes it spans"
    );

    let ready = finish_resize(
        &mut target,
        ResizeCompletion::Completed,
        &capture,
        &diagnostics,
    );
    assert!(matches!(
        ready,
        Some(SnapshotWorkerEvent::Ready { generation: 1, .. })
    ));
    assert_eq!(
        target.resized_ratio,
        Some(2.0),
        "the ratio is recorded only once the write was issued"
    );
    assert_eq!(*capture.captures.borrow(), 2);
}

#[test]
fn finish_resize_captures_immediately_without_post_write_readback() {
    let capture = Shot {
        outcome: Ok(screenshot()),
        captures: RefCell::new(0),
    };
    let diagnostics = Diagnostics::default();
    let mut target = RefreshTarget::new(
        WindowId(7),
        Rect::new(100.0, 100.0, 400.0, 200.0),
        1,
        Size::new(800.0, 400.0),
    );
    let started = Instant::now();
    let event = finish_resize(
        &mut target,
        ResizeCompletion::Completed,
        &capture,
        &diagnostics,
    );
    assert!(
        started.elapsed() < Duration::from_millis(50),
        "finish_resize must not sleep/poll for AX readback"
    );
    assert!(matches!(event, Some(SnapshotWorkerEvent::Ready { .. })));
    assert_eq!(*capture.captures.borrow(), 1);
}

/// Item #170 (H2): the engine's answer is what releases the worker. A
/// `Deferred` completion clears `resize_requested`, so the next refresh
/// captures instead of staying parked on a request it never hears back from.
#[test]
fn a_deferred_completion_releases_the_worker_from_its_resize_request() {
    let desktop = Desktop {
        live: live(Rect::new(1919.0, 1079.0, 800.0, 400.0)),
    };
    let capture = Shot {
        outcome: Ok(screenshot()),
        captures: RefCell::new(0),
    };
    let diagnostics = Diagnostics::default();
    let mut target = RefreshTarget::new(
        WindowId(7),
        Rect::new(100.0, 100.0, 400.0, 200.0),
        1,
        Size::new(800.0, 400.0),
    );

    assert!(matches!(
        refresh_target(&mut target, &desktop, &capture, &diagnostics),
        Some(SnapshotWorkerEvent::ResizeRequest { .. })
    ));
    assert!(
        refresh_target(&mut target, &desktop, &capture, &diagnostics).is_none(),
        "until the engine answers, the worker must not capture"
    );

    let event = finish_resize(
        &mut target,
        ResizeCompletion::Deferred,
        &capture,
        &diagnostics,
    );

    assert!(!target.resize_requested, "the answer releases the request");
    assert_eq!(
        *capture.captures.borrow(),
        1,
        "the released worker captures instead of starving the stand-in"
    );
    assert!(matches!(event, Some(SnapshotWorkerEvent::Ready { .. })));
}
