//! Review finding 1 (#138b): a snapshot worker `Ready` can arrive while a
//! resident cover is mid-flight. Its presentation must use the flight's
//! visible endpoint — the rect the flight was started toward — not the stale
//! pre-flight presented rect: the platform's flight-aware present would
//! otherwise cancel the animation and teleport the cover back.

use super::super::EngineStandIns;
use super::support::{Presenter, RecordingWriter, Runtime, managed, screenshot};
use crate::snapshot_worker::SnapshotWorkerEvent;
use spool_domain::{Rect, Size, SnapshotTarget, StandInContent, StandInPresenter, WindowId};
use std::cell::RefCell;
use std::rc::Rc;

#[test]
fn snapshot_ready_during_a_flight_presents_at_the_flight_target() {
    let runtime = Rc::new(RefCell::new(Runtime::default()));
    let presenter = Presenter::default();
    let rects = presenter.rects.clone();
    let events = presenter.events.clone();
    let mut managed = managed(
        Box::new(presenter),
        Box::new(runtime.clone()),
        Box::new(RecordingWriter::default()),
    );
    let window_id = WindowId(90);
    let before_flight = Rect::new(0.0, 0.0, 400.0, 300.0);
    let flight_target = Rect::new(240.0, 40.0, 400.0, 300.0);
    managed.present(
        window_id,
        before_flight,
        StandInContent::Snapshot(Some(screenshot(1))),
    );
    managed.register_snapshot(
        window_id,
        SnapshotTarget {
            target_aspect_ratio: 4.0 / 3.0,
            best_capture_size: Size::new(400.0, 300.0),
        },
    );
    assert!(managed.animate_stand_in_frame(window_id, flight_target, 160));
    let generation = runtime
        .borrow()
        .registrations
        .borrow()
        .last()
        .expect("the snapshot registration")
        .1;
    runtime
        .borrow()
        .events
        .borrow_mut()
        .push(SnapshotWorkerEvent::Ready {
            window_id,
            generation,
            screenshot: screenshot(2),
        });

    managed.drain_events();

    assert_eq!(
        rects.borrow().last().copied(),
        Some((window_id, flight_target)),
        "the Ready presents at the flight's endpoint, never the pre-flight rect"
    );
    assert_eq!(
        events.borrow().last().cloned(),
        Some((window_id, StandInContent::Snapshot(Some(screenshot(2))))),
        "the fresh capture reaches the presenter"
    );
}
