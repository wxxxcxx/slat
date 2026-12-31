use super::super::{
    RefreshTarget, ResizeCompletion, SnapshotWorkerEvent, finish_resize, refresh_target,
};
use super::support::{
    AbsentDesktop, Desktop, Diagnostics, Shot, live, live_without_any_frame, live_without_ax_frame,
    screenshot,
};
use slat_platform_api::legacy::{
    Capture, CaptureFailure, DiagnosticLevel, Rect, Size, WindowId, WindowScreenshot,
};
use std::cell::RefCell;
use std::collections::VecDeque;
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

/// Item #170 P2: a window whose `AXFrame` is unreadable still has
/// WindowServer bounds, and the park target only needs an origin. Returning
/// silently there starved the stand-in of every capture for as long as the
/// Accessibility read stayed empty.
#[test]
fn an_unknown_ax_frame_parks_by_the_bounds_origin_instead_of_starving() {
    let desktop = Desktop {
        live: live_without_ax_frame(Rect::new(1919.0, 1079.0, 800.0, 400.0)),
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

    assert!(
        matches!(
            event,
            Some(SnapshotWorkerEvent::ResizeRequest { ref frame, .. })
                if *frame == Rect::new(1919.0, 1079.0, 800.0, 400.0)
        ),
        "the bounds origin parks the window; a missing AX frame is not a reason to skip the capture"
    );
    assert!(
        diagnostics.events.borrow().iter().any(|event| {
            event.level == DiagnosticLevel::Info
                && event.fields.get("window").map(String::as_str) == Some("7")
        }),
        "the degraded geometry read is recorded instead of staying silent"
    );
}

/// Item #170 P2: with no geometry fact at all, the first refresh captures the
/// frame the window has now (a capture needs only the window id) instead of
/// returning `None` forever.
#[test]
fn a_window_with_no_frame_fact_still_yields_one_capture() {
    let desktop = Desktop {
        live: live_without_any_frame(),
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
    assert!(
        matches!(
            event,
            Some(SnapshotWorkerEvent::Ready { generation: 1, .. })
        ),
        "a window with no parkable origin still gets a frame on the stand-in"
    );
    assert_eq!(*capture.captures.borrow(), 1);

    let retry = refresh_target(&mut target, &desktop, &capture, &diagnostics);
    assert!(
        retry.is_none(),
        "the frame already on the stand-in is not re-captured every tick"
    );
    assert_eq!(*capture.captures.borrow(), 1);
}

/// Item #170 P2: an unreadable live window left every tick silent. It now
/// leaves one Info record per interval, so a starved stand-in is diagnosable.
#[test]
fn an_unreadable_live_window_is_diagnosed_instead_of_starving_silently() {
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

    assert!(
        refresh_target(&mut target, &AbsentDesktop, &capture, &diagnostics).is_none(),
        "a window the live facts do not describe is not captured"
    );
    let events = diagnostics.events.borrow();
    assert_eq!(events.len(), 1, "one starvation record on the first tick");
    assert_eq!(events[0].level, DiagnosticLevel::Info);
    assert!(
        events[0].message.contains("starved"),
        "the message says why the stand-in stays without a frame: {}",
        events[0].message
    );
    assert_eq!(
        events[0].fields.get("window").map(String::as_str),
        Some("7")
    );
    drop(events);

    assert!(refresh_target(&mut target, &AbsentDesktop, &capture, &diagnostics).is_none());
    assert_eq!(
        diagnostics.events.borrow().len(),
        1,
        "a starved target restates itself at most once per minute, not once per tick"
    );
    assert_eq!(*capture.captures.borrow(), 0);
}

/// Item #170 P4: an uncapturable window is the visible blank stand-in. It
/// reaches the log at a level the file sink writes; `Debug` was never enabled.
#[test]
fn a_window_capture_unavailable_is_reported_at_notice() {
    let capture = Shot {
        outcome: Err(CaptureFailure::Unavailable("capture timed out".into())),
        captures: RefCell::new(0),
    };
    let diagnostics = Diagnostics::default();
    let mut target = RefreshTarget::new(
        WindowId(7),
        Rect::new(100.0, 100.0, 400.0, 200.0),
        1,
        Size::new(800.0, 400.0),
    );

    let event = finish_resize(
        &mut target,
        ResizeCompletion::Completed,
        &capture,
        &diagnostics,
    );
    assert!(matches!(
        event,
        Some(SnapshotWorkerEvent::Unavailable { generation: 1, .. })
    ));

    let events = diagnostics.events.borrow();
    assert_eq!(events.len(), 1);
    assert_eq!(
        events[0].level,
        DiagnosticLevel::Notice,
        "a window that cannot be captured must be visible in the log"
    );
    assert!(events[0].message.contains("unavailable"));
    assert_eq!(
        events[0].fields.get("reason").map(String::as_str),
        Some("capture timed out")
    );
}

/// Item #170 review: the starvation and capture-failure records must not
/// share one throttle slot. A window whose frame read is degraded is exactly
/// the window whose capture tends to fail, so one shared slot swallowed the
/// `Notice` that says the capture failed.
#[test]
fn an_unavailable_capture_is_reported_even_after_a_degraded_frame_read() {
    let desktop = Desktop {
        live: live_without_any_frame(),
    };
    let capture = Shot {
        outcome: Err(CaptureFailure::Unavailable("capture timed out".into())),
        captures: RefCell::new(0),
    };
    let diagnostics = Diagnostics::default();
    let mut target = RefreshTarget::new(
        WindowId(7),
        Rect::new(100.0, 100.0, 400.0, 200.0),
        1,
        Size::new(800.0, 400.0),
    );

    // No geometry fact at all: one Info degraded record, then the capture
    // attempt fails.
    let event = refresh_target(&mut target, &desktop, &capture, &diagnostics);
    assert!(matches!(
        event,
        Some(SnapshotWorkerEvent::Unavailable { .. })
    ));

    let events = diagnostics.events.borrow();
    assert_eq!(events.len(), 2, "one Info and one Notice: {events:?}");
    assert_eq!(events[0].level, DiagnosticLevel::Info);
    assert_eq!(events[1].level, DiagnosticLevel::Notice);
    assert!(events[1].message.contains("unavailable"));
}

/// Item #170 P2: the two early returns that used to be silent for a whole
/// episode — an open resize request and a deferral that keeps the captured
/// ratio — now each leave one Info record.
#[test]
fn an_open_resize_request_and_a_deferred_retry_are_diagnosed() {
    let desktop = Desktop {
        live: live(Rect::new(1919.0, 1079.0, 800.0, 400.0)),
    };
    let capture = Shot {
        outcome: Ok(screenshot()),
        captures: RefCell::new(0),
    };

    let open_diagnostics = Diagnostics::default();
    let mut open = RefreshTarget::new(
        WindowId(7),
        Rect::new(100.0, 100.0, 400.0, 200.0),
        1,
        Size::new(800.0, 400.0),
    );
    assert!(matches!(
        refresh_target(&mut open, &desktop, &capture, &open_diagnostics),
        Some(SnapshotWorkerEvent::ResizeRequest { .. })
    ));
    assert!(refresh_target(&mut open, &desktop, &capture, &open_diagnostics).is_none());
    assert!(
        open_diagnostics.events.borrow().iter().any(|event| {
            event.level == DiagnosticLevel::Info
                && event.fields.get("reason").map(String::as_str) == Some("resizeInFlight")
        }),
        "an unanswered resize request is diagnosed: {:?}",
        open_diagnostics.events.borrow()
    );

    // A target that already holds a frame but whose ratio changed: the first
    // deferral has nothing new to capture, so the refresh stays silent except
    // for one Info record.
    let deferred_diagnostics = Diagnostics::default();
    let mut deferred = RefreshTarget::new(
        WindowId(7),
        Rect::new(100.0, 100.0, 400.0, 200.0),
        1,
        Size::new(800.0, 400.0),
    );
    deferred.last_captured_ratio = Some(2.0);
    deferred.resized_ratio = Some(2.0);
    deferred.target.target_aspect_ratio = 1.0;
    assert!(matches!(
        refresh_target(&mut deferred, &desktop, &capture, &deferred_diagnostics),
        Some(SnapshotWorkerEvent::ResizeRequest { .. })
    ));
    assert!(
        finish_resize(
            &mut deferred,
            ResizeCompletion::Deferred,
            &capture,
            &deferred_diagnostics
        )
        .is_none()
    );
    assert_eq!(*capture.captures.borrow(), 0, "no capture while waiting");
    assert!(
        deferred_diagnostics.events.borrow().iter().any(|event| {
            event.level == DiagnosticLevel::Info
                && event.fields.get("reason").map(String::as_str) == Some("deferredResize")
        }),
        "a deferral that keeps the captured ratio is diagnosed: {:?}",
        deferred_diagnostics.events.borrow()
    );
}

#[test]
fn capture_target_uses_the_decoded_capture_path() {
    struct DecodedCapture {
        decoded_calls: RefCell<usize>,
    }
    impl Capture for DecodedCapture {
        fn capture(&self, _window_id: WindowId) -> Result<WindowScreenshot, CaptureFailure> {
            panic!("worker must ask for the decoded capture, not PNG bytes");
        }
        fn capture_decoded(
            &self,
            _window_id: WindowId,
        ) -> Result<WindowScreenshot, CaptureFailure> {
            *self.decoded_calls.borrow_mut() += 1;
            Ok(screenshot())
        }
    }

    let desktop = Desktop {
        live: live(Rect::new(0.0, 0.0, 800.0, 400.0)),
    };
    let capture = DecodedCapture {
        decoded_calls: RefCell::new(0),
    };
    let diagnostics = Diagnostics::default();
    let mut target = RefreshTarget::new(
        WindowId(7),
        Rect::new(0.0, 0.0, 400.0, 200.0),
        1,
        Size::new(800.0, 400.0),
    );
    let request = refresh_target(&mut target, &desktop, &capture, &diagnostics);
    assert!(matches!(
        request,
        Some(SnapshotWorkerEvent::ResizeRequest { .. })
    ));
    let event = finish_resize(
        &mut target,
        ResizeCompletion::Completed,
        &capture,
        &diagnostics,
    );

    assert!(matches!(event, Some(SnapshotWorkerEvent::Ready { .. })));
    assert_eq!(*capture.decoded_calls.borrow(), 1);
}

/// Capture stub returning a scripted sequence of frames.
struct ScriptedCapture {
    outcomes: RefCell<VecDeque<Result<WindowScreenshot, CaptureFailure>>>,
    captures: RefCell<usize>,
}

impl Capture for ScriptedCapture {
    fn capture(&self, _window_id: WindowId) -> Result<WindowScreenshot, CaptureFailure> {
        *self.captures.borrow_mut() += 1;
        self.outcomes
            .borrow_mut()
            .pop_front()
            .unwrap_or_else(screenshot_ok)
    }
}

fn screenshot_ok() -> Result<WindowScreenshot, CaptureFailure> {
    Ok(screenshot())
}

fn transparent_screenshot() -> WindowScreenshot {
    WindowScreenshot {
        data: Vec::new(),
        pixel_width: 2,
        pixel_height: 1,
        decoded_rgba: Some(slat_platform_api::legacy::RgbaPixels::new(
            vec![0u8; 8],
            2,
            1,
        )),
    }
}

/// The worker rejects a transparent frame itself: it emits `Unavailable`, does
/// not mark the target captured, and the next refresh retries and succeeds.
#[test]
fn a_blank_frame_is_unavailable_and_does_not_mark_the_target_captured() {
    let desktop = Desktop {
        live: live(Rect::new(1919.0, 1079.0, 800.0, 400.0)),
    };
    let capture = ScriptedCapture {
        outcomes: RefCell::new(VecDeque::from([
            Ok(transparent_screenshot()),
            Ok(screenshot()),
        ])),
        captures: RefCell::new(0),
    };
    let diagnostics = Diagnostics::default();
    let mut target = RefreshTarget::new(
        WindowId(7),
        Rect::new(100.0, 100.0, 400.0, 200.0),
        1,
        Size::new(800.0, 400.0),
    );
    target.resized_ratio = Some(2.0);

    let first = refresh_target(&mut target, &desktop, &capture, &diagnostics);
    assert!(matches!(
        first,
        Some(SnapshotWorkerEvent::Unavailable { generation: 1, .. })
    ));
    assert_eq!(target.last_captured_ratio, None);
    assert!(
        diagnostics.events.borrow().iter().any(|event| {
            event.level == DiagnosticLevel::Notice
                && event.fields.get("reason").map(String::as_str)
                    == Some("blank frame (fully transparent)")
        }),
        "blank frame is diagnosed at Notice: {:?}",
        diagnostics.events.borrow()
    );

    let second = refresh_target(&mut target, &desktop, &capture, &diagnostics);
    assert!(matches!(second, Some(SnapshotWorkerEvent::Ready { .. })));
    assert_eq!(target.last_captured_ratio, Some(2.0));
}

/// A deferred resize after only transparent frames keeps retrying instead of
/// starving with `deferredResize`.
#[test]
fn deferred_resize_after_only_blank_frames_retries_instead_of_starving() {
    let desktop = Desktop {
        live: live(Rect::new(1919.0, 1079.0, 800.0, 400.0)),
    };
    let capture = ScriptedCapture {
        outcomes: RefCell::new(VecDeque::from([
            Ok(transparent_screenshot()),
            Ok(screenshot()),
        ])),
        captures: RefCell::new(0),
    };
    let diagnostics = Diagnostics::default();
    let mut target = RefreshTarget::new(
        WindowId(7),
        Rect::new(100.0, 100.0, 400.0, 200.0),
        1,
        Size::new(800.0, 400.0),
    );
    target.resized_ratio = Some(2.0);
    target.target.target_aspect_ratio = 4.0;

    assert!(matches!(
        refresh_target(&mut target, &desktop, &capture, &diagnostics),
        Some(SnapshotWorkerEvent::ResizeRequest { .. })
    ));
    let deferred = finish_resize(
        &mut target,
        ResizeCompletion::Deferred,
        &capture,
        &diagnostics,
    );
    assert!(matches!(
        deferred,
        Some(SnapshotWorkerEvent::Unavailable { generation: 1, .. })
    ));
    assert_eq!(target.last_captured_ratio, None);
    assert!(
        diagnostics.events.borrow().iter().all(|event| {
            event.fields.get("reason").map(String::as_str) != Some("deferredResize")
        }),
        "blank frames must not starve the deferred branch"
    );

    assert!(matches!(
        refresh_target(&mut target, &desktop, &capture, &diagnostics),
        Some(SnapshotWorkerEvent::ResizeRequest { .. })
    ));
    let retried = finish_resize(
        &mut target,
        ResizeCompletion::Deferred,
        &capture,
        &diagnostics,
    );
    assert!(matches!(
        retried,
        Some(SnapshotWorkerEvent::Ready { generation: 1, .. })
    ));
    assert_eq!(target.last_captured_ratio, Some(4.0));
    assert_eq!(*capture.captures.borrow(), 2);
}
