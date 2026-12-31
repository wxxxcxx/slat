use super::super::{StandInHost, StandInHostPorts};
use super::support::ControlGrace;
use super::support::legacy_surface_to_logical;
use super::support::{
    Presenter, RecordingDiagnostics, RecordingWriter, Runtime, managed, screenshot,
};
use slat_platform_api::ParkingSuppressionOwner;
use slat_platform_api::legacy::{
    DiagnosticLevel, Rect, Size, SnapshotTarget, StandInContent, StandInPresenter, WindowId,
};
use slat_platform_api::{ResizeCompletion, SnapshotWorkerEvent};
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;

#[test]
fn resize_requests_are_written_on_the_calling_engine_loop_thread() {
    let runtime = Rc::new(RefCell::new(Runtime::default()));
    let writer = RecordingWriter::default();
    let writes = writer.writes.clone();
    let mut managed = managed(
        Box::new(Presenter {
            events: Rc::default(),
            dismissed: Rc::default(),
            ..Presenter::default()
        }),
        Box::new(runtime.clone()),
        Box::new(writer),
    );
    let window_id = WindowId(59);
    managed.register_snapshot(
        legacy_surface_to_logical(window_id),
        SnapshotTarget {
            target_aspect_ratio: 2.0,
            best_capture_size: Size::new(800.0, 400.0),
        },
    );
    let generation = managed
        .generation_for(legacy_surface_to_logical(window_id))
        .unwrap();
    runtime
        .borrow()
        .events
        .borrow_mut()
        .push(SnapshotWorkerEvent::ResizeRequest {
            window_id,
            generation,
            frame: Rect::new(1919.0, 1079.0, 800.0, 400.0),
        });

    let engine_loop_thread = std::thread::current().id();
    managed.drain_events();

    assert_eq!(
        writes.borrow().as_slice(),
        &[(
            engine_loop_thread,
            window_id,
            Rect::new(1919.0, 1079.0, 800.0, 400.0)
        )]
    );
    assert_eq!(
        runtime.borrow().resize_results.borrow().as_slice(),
        &[(window_id, generation, ResizeCompletion::Completed)]
    );
}

#[test]
fn a_resize_request_during_a_control_actions_grace_is_deferred_and_retried_afterwards() {
    let runtime = Rc::new(RefCell::new(Runtime::default()));
    let writer = RecordingWriter::default();
    let writes = writer.writes.clone();
    let mut managed = managed(
        Box::new(Presenter::default()),
        Box::new(runtime.clone()),
        Box::new(writer),
    );
    let grace = ControlGrace::empty();
    managed.bind_control_grace(grace.clone());
    let window_id = WindowId(59);
    managed.register_snapshot(
        legacy_surface_to_logical(window_id),
        SnapshotTarget {
            target_aspect_ratio: 2.0,
            best_capture_size: Size::new(800.0, 400.0),
        },
    );
    let generation = managed
        .generation_for(legacy_surface_to_logical(window_id))
        .unwrap();
    grace.test_seed(legacy_surface_to_logical(window_id));
    let frame = Rect::new(1919.0, 1079.0, 800.0, 400.0);
    let request = SnapshotWorkerEvent::ResizeRequest {
        window_id,
        generation,
        frame,
    };

    runtime.borrow().events.borrow_mut().push(request.clone());
    managed.drain_events();

    assert!(
        writes.borrow().is_empty(),
        "a control action owns the frame: the grace period must not park the window"
    );
    assert_eq!(
        runtime.borrow().resize_results.borrow().as_slice(),
        &[(window_id, generation, ResizeCompletion::Deferred)],
        "the skipped resize is reported as deferred, never as completed"
    );

    grace.test_clear();
    runtime.borrow().events.borrow_mut().push(request);
    managed.drain_events();

    assert_eq!(
        writes.borrow().as_slice(),
        &[(std::thread::current().id(), window_id, frame)],
        "once the grace ends the same generation's request is written"
    );
    assert_eq!(
        runtime.borrow().resize_results.borrow().as_slice(),
        &[
            (window_id, generation, ResizeCompletion::Deferred),
            (window_id, generation, ResizeCompletion::Completed),
        ]
    );
}

/// A layout transition animating a window suppresses the aspect-drift
/// parking linkage for exactly that window (ADR-0041, ticket 02): the
/// request is deferred with its own diagnostic, the real window is never
/// written, and the linkage resumes once the animation finishes. The two
/// suppression owners are independent: clearing one never lifts the other.
#[test]
fn a_resize_request_under_a_layout_transition_is_suppressed_until_the_animation_ends() {
    let runtime = Rc::new(RefCell::new(Runtime::default()));
    let writer = RecordingWriter::default();
    let writes = writer.writes.clone();
    let diagnostics = RecordingDiagnostics::default();
    let events = diagnostics.0.clone();
    let mut managed = StandInHost::new(
        StandInHostPorts {
            presenter: Box::new(Presenter::default()),
            snapshots: Box::new(runtime.clone()),
            writer: Box::new(writer),
            window_reading: Box::new(slat_testkit::ScriptedDesktop::default()),
            display_reading: Box::new(slat_testkit::ScriptedDesktop::default()),
            diagnostics: Box::new(diagnostics),
        },
        500,
    );
    let window_id = WindowId(59);
    managed.register_snapshot(
        legacy_surface_to_logical(window_id),
        SnapshotTarget {
            target_aspect_ratio: 2.0,
            best_capture_size: Size::new(800.0, 400.0),
        },
    );
    let generation = managed
        .generation_for(legacy_surface_to_logical(window_id))
        .unwrap();
    managed.set_parking_suppressed(
        ParkingSuppressionOwner::Transition,
        &BTreeSet::from([legacy_surface_to_logical(window_id)]),
    );
    let request = SnapshotWorkerEvent::ResizeRequest {
        window_id,
        generation,
        frame: Rect::new(1919.0, 1079.0, 800.0, 400.0),
    };
    runtime.borrow().events.borrow_mut().push(request.clone());
    managed.drain_events();

    assert!(
        writes.borrow().is_empty(),
        "the animating window's real window is never written mid-animation"
    );
    assert_eq!(
        runtime.borrow().resize_results.borrow().as_slice(),
        &[(window_id, generation, ResizeCompletion::Deferred)],
        "the animating window's skipped resize is deferred, never completed"
    );
    let suppressed: Vec<String> = events
        .borrow()
        .iter()
        .filter(|event| {
            event.message == "stand-in resize parking suppressed during layout transition"
        })
        .map(|event| {
            format!(
                "{}|{}|{}",
                event.fields.get("window").map(String::as_str).unwrap_or(""),
                event.fields.get("reason").map(String::as_str).unwrap_or(""),
                event.level == DiagnosticLevel::Notice
            )
        })
        .collect();
    assert_eq!(
        suppressed,
        &["59|layoutTransition|true".to_string()],
        "the transition suppression is not silent"
    );

    managed.set_parking_suppressed(ParkingSuppressionOwner::Transition, &BTreeSet::new());
    runtime.borrow().events.borrow_mut().push(request);
    managed.drain_events();

    assert!(
        writes
            .borrow()
            .iter()
            .any(|(_, window_id, _)| *window_id == WindowId(59)),
        "once the animation ends the same window's request is written again"
    );
}

/// While a layout transition suppresses the resize (the real worker
/// answers `Deferred`), a never-captured stand-in still receives one
/// old-ratio `Ready` frame — the cover shows the stretched screenshot
/// instead of blank glass for the whole animation.
#[test]
fn a_suppressed_transition_standin_still_receives_one_old_ratio_frame() {
    let runtime = Rc::new(RefCell::new(Runtime::default()));
    let writer = RecordingWriter::default();
    let writes = writer.writes.clone();
    let presented = Rc::new(RefCell::new(Vec::new()));
    let presenter = Presenter {
        events: presented.clone(),
        ..Presenter::default()
    };
    let mut managed = managed(
        Box::new(presenter),
        Box::new(runtime.clone()),
        Box::new(writer),
    );
    let window_id = WindowId(59);
    managed.present(
        legacy_surface_to_logical(window_id),
        Rect::new(0.0, 0.0, 400.0, 200.0),
        StandInContent::Snapshot(None),
    );
    managed.register_snapshot(
        legacy_surface_to_logical(window_id),
        SnapshotTarget {
            target_aspect_ratio: 2.0,
            best_capture_size: Size::new(800.0, 400.0),
        },
    );
    let generation = managed
        .generation_for(legacy_surface_to_logical(window_id))
        .unwrap();
    managed.set_parking_suppressed(
        ParkingSuppressionOwner::Transition,
        &BTreeSet::from([legacy_surface_to_logical(window_id)]),
    );

    let request = SnapshotWorkerEvent::ResizeRequest {
        window_id,
        generation,
        frame: Rect::new(1919.0, 1079.0, 800.0, 400.0),
    };
    runtime.borrow().events.borrow_mut().push(request.clone());
    managed.drain_events();
    assert_eq!(
        runtime.borrow().resize_results.borrow().as_slice(),
        &[(window_id, generation, ResizeCompletion::Deferred)],
        "the suppression still defers the write"
    );
    // Simulate the worker's first-deferral capture (the fix under test):
    // the `Ready` frame flows into the cover even while suppressed.
    runtime
        .borrow()
        .events
        .borrow_mut()
        .push(SnapshotWorkerEvent::Ready {
            window_id,
            generation,
            screenshot: screenshot(4),
        });
    runtime.borrow().events.borrow_mut().push(request.clone());
    managed.drain_events();

    let contents: Vec<StandInContent> = presented
        .borrow()
        .iter()
        .filter(|(stand_in, _)| *stand_in == window_id)
        .map(|(_, content)| content.clone())
        .collect();
    assert!(
        contents
            .iter()
            .any(|content| matches!(content, StandInContent::Snapshot(Some(_)))),
        "the animating stand-in received the old-ratio frame: {contents:?}"
    );
    assert!(
        writes.borrow().is_empty(),
        "the suppressed episode never wrote the real window"
    );
}

#[test]
fn a_deferred_resize_never_wakes_a_dismissed_standin() {
    let runtime = Rc::new(RefCell::new(Runtime::default()));
    let writer = RecordingWriter::default();
    let writes = writer.writes.clone();
    let dismissed = Rc::new(RefCell::new(Vec::new()));
    let mut managed = managed(
        Box::new(Presenter {
            dismissed: dismissed.clone(),
            ..Presenter::default()
        }),
        Box::new(runtime.clone()),
        Box::new(writer),
    );
    let grace = ControlGrace::empty();
    managed.bind_control_grace(grace.clone());
    let window_id = WindowId(59);
    managed.present(
        legacy_surface_to_logical(window_id),
        Rect::new(0.0, 0.0, 400.0, 200.0),
        StandInContent::Snapshot(None),
    );
    managed.register_snapshot(
        legacy_surface_to_logical(window_id),
        SnapshotTarget {
            target_aspect_ratio: 2.0,
            best_capture_size: Size::new(800.0, 400.0),
        },
    );
    let generation = managed
        .generation_for(legacy_surface_to_logical(window_id))
        .unwrap();
    grace.test_seed(legacy_surface_to_logical(window_id));
    let request = SnapshotWorkerEvent::ResizeRequest {
        window_id,
        generation,
        frame: Rect::new(1919.0, 1079.0, 800.0, 400.0),
    };
    runtime.borrow().events.borrow_mut().push(request.clone());
    managed.drain_events();
    assert_eq!(
        runtime.borrow().resize_results.borrow().as_slice(),
        &[(window_id, generation, ResizeCompletion::Deferred)]
    );

    managed.dismiss(legacy_surface_to_logical(window_id));
    runtime.borrow().events.borrow_mut().push(request);
    managed.drain_events();

    assert_eq!(dismissed.borrow().as_slice(), &[window_id]);
    assert!(
        writes.borrow().is_empty(),
        "a dismissed stand-in's deferred resize must not write anything later"
    );
    assert_eq!(
        runtime.borrow().resize_results.borrow().len(),
        1,
        "the stale generation is discarded instead of completing after the dismiss"
    );
}

/// Item #170 (H2): a request from a window the visible set no longer holds
/// still gets a completion. The worker pins `resize_requested` until it
/// hears back, so a silently dropped request would stop every later capture
/// and the stand-in would keep its stale or missing content.
#[test]
fn a_resize_request_from_an_invisible_window_is_deferred_instead_of_dropped() {
    let runtime = Rc::new(RefCell::new(Runtime::default()));
    let writer = RecordingWriter::default();
    let writes = writer.writes.clone();
    let mut managed = managed(
        Box::new(Presenter::default()),
        Box::new(runtime.clone()),
        Box::new(writer),
    );
    let window_id = WindowId(60);
    managed.register_snapshot(
        legacy_surface_to_logical(window_id),
        SnapshotTarget {
            target_aspect_ratio: 2.0,
            best_capture_size: Size::new(800.0, 400.0),
        },
    );
    let generation = managed
        .generation_for(legacy_surface_to_logical(window_id))
        .unwrap();
    // The visibility sync rewrote the set without this window while its
    // worker kept asking for the resize.
    managed.forget_visible_window_for_test(legacy_surface_to_logical(window_id));
    let frame = Rect::new(1919.0, 1079.0, 800.0, 400.0);
    let request = SnapshotWorkerEvent::ResizeRequest {
        window_id,
        generation,
        frame,
    };
    runtime.borrow().events.borrow_mut().push(request.clone());
    managed.drain_events();

    assert!(
        writes.borrow().is_empty(),
        "an invisible window's frame is not parked"
    );
    assert_eq!(
        runtime.borrow().resize_results.borrow().as_slice(),
        &[(window_id, generation, ResizeCompletion::Deferred)],
        "the request is answered, so the worker can ask again"
    );

    // The window is visible again: the same generation's next request is
    // honoured, which is what a permanently stuck worker could never reach.
    managed.present(
        legacy_surface_to_logical(window_id),
        Rect::new(0.0, 0.0, 400.0, 200.0),
        StandInContent::Snapshot(None),
    );
    runtime.borrow().events.borrow_mut().push(request);
    managed.drain_events();

    assert_eq!(
        writes.borrow().as_slice(),
        &[(std::thread::current().id(), window_id, frame)],
        "the resumed worker's request is written once it is visible again"
    );
    assert_eq!(
        runtime.borrow().resize_results.borrow().as_slice(),
        &[
            (window_id, generation, ResizeCompletion::Deferred),
            (window_id, generation, ResizeCompletion::Completed),
        ]
    );
}

/// A cover the Split Handle drag follows records every followed frame as its
/// presented rect: a snapshot worker `Ready` landing while the pointer pauses
/// (no motion, no tick) re-presents the cover where the drag left it, never
/// at the pre-drag rect the drag raised it at (split-handle-polish ticket 01).
#[test]
fn snapshot_ready_during_a_split_handle_pause_presents_at_the_followed_frame() {
    let runtime = Rc::new(RefCell::new(Runtime::default()));
    let presenter = Presenter::default();
    let rects = presenter.rects.clone();
    let mut managed = managed(
        Box::new(presenter),
        Box::new(runtime.clone()),
        Box::new(RecordingWriter::default()),
    );
    let logical = legacy_surface_to_logical(WindowId(59));
    let before_drag = Rect::new(0.0, 0.0, 400.0, 300.0);
    let dragged_to = Rect::new(120.0, 0.0, 280.0, 300.0);
    managed.present(
        logical,
        before_drag,
        StandInContent::Snapshot(Some(screenshot(1))),
    );
    managed.register_snapshot(
        logical,
        SnapshotTarget {
            target_aspect_ratio: 4.0 / 3.0,
            best_capture_size: Size::new(400.0, 300.0),
        },
    );
    let generation = runtime
        .borrow()
        .registrations
        .borrow()
        .last()
        .expect("the snapshot registration")
        .1;

    assert!(
        managed.follow_frame(logical, dragged_to),
        "the followed frame is written"
    );
    assert_eq!(
        managed.presented(logical).map(|s| s.rect),
        Some(dragged_to),
        "a follow records the frame as the presented rect"
    );
    // The pointer pauses mid-drag: the worker's own clock delivers a capture.
    runtime
        .borrow()
        .events
        .borrow_mut()
        .push(SnapshotWorkerEvent::Ready {
            window_id: WindowId(59),
            generation,
            screenshot: screenshot(2),
        });
    managed.drain_events();

    assert_eq!(
        rects.borrow().last().copied(),
        Some((WindowId(59), dragged_to)),
        "the Ready presents at the followed frame, never the pre-drag rect"
    );
}

/// The plain per-tick `set_stand_in_frame` keeps the timeline's endpoint as
/// the presented rect: a flight's `Ready` must not be re-framed to an
/// intermediate frame. The two writes stay distinct.
#[test]
fn a_timeline_frame_write_still_keeps_the_endpoint_as_the_presented_rect() {
    let runtime = Rc::new(RefCell::new(Runtime::default()));
    let presenter = Presenter::default();
    let rects = presenter.rects.clone();
    let mut managed = managed(
        Box::new(presenter),
        Box::new(runtime.clone()),
        Box::new(RecordingWriter::default()),
    );
    let logical = legacy_surface_to_logical(WindowId(60));
    let endpoint = Rect::new(240.0, 40.0, 400.0, 300.0);
    managed.present(
        logical,
        Rect::new(0.0, 0.0, 400.0, 300.0),
        StandInContent::Snapshot(Some(screenshot(1))),
    );
    managed.register_snapshot(
        logical,
        SnapshotTarget {
            target_aspect_ratio: 4.0 / 3.0,
            best_capture_size: Size::new(400.0, 300.0),
        },
    );
    let generation = runtime
        .borrow()
        .registrations
        .borrow()
        .last()
        .expect("the snapshot registration")
        .1;
    managed.begin_stand_in_frame_timeline(logical, endpoint);
    assert!(managed.set_stand_in_frame(logical, Rect::new(100.0, 10.0, 400.0, 300.0)));

    runtime
        .borrow()
        .events
        .borrow_mut()
        .push(SnapshotWorkerEvent::Ready {
            window_id: WindowId(60),
            generation,
            screenshot: screenshot(3),
        });
    managed.drain_events();

    assert_eq!(
        rects.borrow().last().copied(),
        Some((WindowId(60), endpoint)),
        "a per-tick frame never replaces the timeline's endpoint"
    );
}

/// A Split Handle drag's parking suppression is its own owner: it defers the
/// snapshot worker's `ResizeRequest` (no real-window write) for exactly the
/// followed windows, the layout transition set cannot lift it, and clearing
/// it — the release — lets the same request through.
#[test]
fn a_resize_request_under_a_split_handle_drag_is_deferred_until_the_release() {
    let runtime = Rc::new(RefCell::new(Runtime::default()));
    let writer = RecordingWriter::default();
    let writes = writer.writes.clone();
    let mut managed = managed(
        Box::new(Presenter::default()),
        Box::new(runtime.clone()),
        Box::new(writer),
    );
    let followed = legacy_surface_to_logical(WindowId(61));
    let other = legacy_surface_to_logical(WindowId(62));
    for logical in [followed, other] {
        managed.present(
            logical,
            Rect::new(0.0, 0.0, 400.0, 300.0),
            StandInContent::Snapshot(None),
        );
        managed.register_snapshot(
            logical,
            SnapshotTarget {
                target_aspect_ratio: 4.0 / 3.0,
                best_capture_size: Size::new(400.0, 300.0),
            },
        );
    }
    let generation_of = |id: WindowId| {
        runtime
            .borrow()
            .registrations
            .borrow()
            .iter()
            .find(|(window, _)| *window == id)
            .expect("registered")
            .1
    };
    let park_frame = Rect::new(1919.0, 1079.0, 400.0, 300.0);
    let request = SnapshotWorkerEvent::ResizeRequest {
        window_id: WindowId(61),
        generation: generation_of(WindowId(61)),
        frame: park_frame,
    };
    managed.set_parking_suppressed(
        ParkingSuppressionOwner::SplitHandleFollow,
        &BTreeSet::from([followed]),
    );

    // A drag pause: the layout boundary rewrites the (empty) transition set,
    // which must not lift the drag's own suppression.
    managed.set_parking_suppressed(ParkingSuppressionOwner::Transition, &BTreeSet::new());
    runtime.borrow().events.borrow_mut().push(request.clone());
    managed.drain_events();
    assert!(
        writes.borrow().is_empty(),
        "the followed window's real surface is not written while the drag holds it"
    );
    assert_eq!(
        runtime.borrow().resize_results.borrow().as_slice(),
        &[(
            WindowId(61),
            request.generation(),
            ResizeCompletion::Deferred
        )],
        "the request is answered, so the worker asks again after the release"
    );

    managed.set_parking_suppressed(ParkingSuppressionOwner::SplitHandleFollow, &BTreeSet::new());
    runtime.borrow().events.borrow_mut().push(request.clone());
    managed.drain_events();
    assert_eq!(
        writes.borrow().as_slice(),
        &[(std::thread::current().id(), WindowId(61), park_frame)],
        "the release lifts the suppression and the same request is written"
    );
}

/// The drag's suppression is scoped to the followed windows: another window's
/// `ResizeRequest` is written during the drag as before.
#[test]
fn a_resize_request_for_an_unfollowed_window_is_written_during_a_split_handle_drag() {
    let runtime = Rc::new(RefCell::new(Runtime::default()));
    let writer = RecordingWriter::default();
    let writes = writer.writes.clone();
    let mut managed = managed(
        Box::new(Presenter::default()),
        Box::new(runtime.clone()),
        Box::new(writer),
    );
    let followed = legacy_surface_to_logical(WindowId(63));
    let other = legacy_surface_to_logical(WindowId(64));
    for logical in [followed, other] {
        managed.present(
            logical,
            Rect::new(0.0, 0.0, 400.0, 300.0),
            StandInContent::Snapshot(None),
        );
        managed.register_snapshot(
            logical,
            SnapshotTarget {
                target_aspect_ratio: 4.0 / 3.0,
                best_capture_size: Size::new(400.0, 300.0),
            },
        );
    }
    let generation = runtime
        .borrow()
        .registrations
        .borrow()
        .iter()
        .find(|(window, _)| *window == WindowId(64))
        .expect("registered")
        .1;
    managed.set_parking_suppressed(
        ParkingSuppressionOwner::SplitHandleFollow,
        &BTreeSet::from([followed]),
    );

    runtime
        .borrow()
        .events
        .borrow_mut()
        .push(SnapshotWorkerEvent::ResizeRequest {
            window_id: WindowId(64),
            generation,
            frame: Rect::new(1919.0, 1079.0, 400.0, 300.0),
        });
    managed.drain_events();

    assert_eq!(
        writes.borrow().len(),
        1,
        "an unfollowed window parks as before"
    );
}
