use super::super::{EngineStandIns, ManagedStandIns};
use super::support::{
    Presenter, RecordingDiagnostics, RecordingWriter, Runtime, managed, screenshot,
};
use crate::engine_host::ControlGrace;
use crate::snapshot_worker::{ResizeCompletion, SnapshotWorkerEvent};
use crate::test_support_ids::legacy_surface_to_logical;
use spool_domain::{
    DiagnosticLevel, Rect, Size, SnapshotTarget, StandInContent, StandInPresenter, WindowId,
};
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
    let mut managed = ManagedStandIns::new(
        Box::new(Presenter::default()),
        Box::new(runtime.clone()),
        Box::new(writer),
        Box::new(spool_testkit::ScriptedDesktop::default()),
        Box::new(spool_testkit::ScriptedDesktop::default()),
        Box::new(diagnostics),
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
    managed.set_transition_resize_parking_suppressed(&BTreeSet::from([legacy_surface_to_logical(
        window_id,
    )]));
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

    managed.set_transition_resize_parking_suppressed(&BTreeSet::new());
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
    managed.set_transition_resize_parking_suppressed(&BTreeSet::from([legacy_surface_to_logical(
        window_id,
    )]));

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
