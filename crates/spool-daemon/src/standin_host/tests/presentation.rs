use super::super::EngineStandIns;
use super::support::{Presenter, RecordingWriter, Runtime, managed, screenshot};
use crate::snapshot_worker::SnapshotWorkerEvent;
use spool_domain::{
    Rect, Size, SnapshotTarget, StandInContent, StandInControl, StandInControlState,
    StandInControlsPresentation, StandInPresenter, WindowId,
};
use std::cell::RefCell;
use std::rc::Rc;

#[test]
fn a_presented_standin_reports_its_platform_window_and_captured_presentation() {
    let runtime = Rc::new(RefCell::new(Runtime::default()));
    let mut managed = managed(
        Box::new(Presenter::default()),
        Box::new(runtime),
        Box::new(RecordingWriter::default()),
    );
    let window_id = WindowId(70);
    let target = SnapshotTarget {
        target_aspect_ratio: 2.0,
        best_capture_size: Size::new(800.0, 400.0),
    };
    managed.present(
        window_id,
        Rect::new(0.0, 0.0, 400.0, 200.0),
        StandInContent::Snapshot(Some(screenshot(4))),
    );
    managed.register_snapshot(window_id, target);

    assert_eq!(
        managed.presented_standins(),
        vec![(window_id, WindowId(1_070))],
        "the engine window maps to the platform window Spool owns"
    );
    assert_eq!(
        managed.standin_content(window_id),
        Some(StandInContent::Snapshot(Some(screenshot(4)))),
        "the last screenshot is capturable before dismiss clears it"
    );
    assert_eq!(managed.standin_snapshot_target(window_id), Some(target));

    managed.dismiss(window_id);

    assert!(managed.presented_standins().is_empty());
    assert_eq!(managed.standin_content(window_id), None);
    assert_eq!(managed.standin_snapshot_target(window_id), None);
}

#[test]
fn control_visibility_and_presentation_reach_the_platform_presenter() {
    let presenter = Presenter::default();
    let visibility = presenter.controls_visibility.clone();
    let controls = presenter.controls.clone();
    let mut managed = managed(
        Box::new(presenter),
        Box::new(Rc::new(RefCell::new(Runtime::default()))),
        Box::new(RecordingWriter::default()),
    );
    let window_id = WindowId(71);
    managed.present(
        window_id,
        Rect::new(0.0, 0.0, 400.0, 200.0),
        StandInContent::Snapshot(None),
    );

    let presentation = StandInControlsPresentation {
        controls: vec![
            StandInControlState {
                control: StandInControl::Close,
                enabled: true,
            },
            StandInControlState {
                control: StandInControl::Minimize,
                enabled: true,
            },
        ],
        hovered: Some(StandInControl::Close),
        pressed: Some(StandInControl::Close),
        focused: true,
    };
    managed.set_controls_visible(window_id, true);
    managed.present_controls(window_id, presentation.clone());
    managed.set_controls_visible(window_id, false);

    assert_eq!(
        visibility.borrow().as_slice(),
        &[(window_id, true), (window_id, false)],
        "the wrapper must forward the fade in and out, not swallow it in the trait default"
    );
    assert_eq!(
        controls.borrow().as_slice(),
        &[(window_id, presentation)],
        "hover and pressed state must reach the platform presenter through the wrapper"
    );
}

#[test]
fn permission_denial_degrades_in_place_and_a_later_frame_restores_snapshot_content() {
    let presented = Rc::new(RefCell::new(Vec::new()));
    let presenter = Presenter {
        events: presented.clone(),
        dismissed: Rc::default(),
        ..Presenter::default()
    };
    let runtime = Rc::new(RefCell::new(Runtime::default()));
    let mut managed = managed(
        Box::new(presenter),
        Box::new(runtime.clone()),
        Box::new(RecordingWriter::default()),
    );
    let window_id = WindowId(62);
    managed.present(
        window_id,
        Rect::new(5.0, 6.0, 400.0, 200.0),
        StandInContent::Snapshot(None),
    );
    managed.register_snapshot(
        window_id,
        SnapshotTarget {
            target_aspect_ratio: 2.0,
            best_capture_size: Size::new(800.0, 400.0),
        },
    );
    let generation = managed.generation_for(window_id).unwrap();
    runtime.borrow().events.borrow_mut().extend([
        SnapshotWorkerEvent::PermissionDenied {
            window_id,
            generation,
        },
        SnapshotWorkerEvent::Ready {
            window_id,
            generation,
            screenshot: screenshot(7),
        },
    ]);
    managed.drain_events();

    assert_eq!(
        presented
            .borrow()
            .iter()
            .map(|event| event.1.clone())
            .collect::<Vec<_>>(),
        vec![
            StandInContent::Snapshot(None),
            StandInContent::Snapshot(None),
            StandInContent::Snapshot(Some(screenshot(7))),
        ],
        "a denied capture keeps the stand-in without snapshot content instead of \
         switching render states"
    );
}

#[test]
fn a_denied_refresh_keeps_the_existing_standin_and_reports_no_new_frame() {
    let presented = Rc::new(RefCell::new(Vec::new()));
    let dismissed = Rc::new(RefCell::new(Vec::new()));
    let presenter = Presenter {
        events: presented.clone(),
        dismissed: dismissed.clone(),
        ..Presenter::default()
    };
    let runtime = Rc::new(RefCell::new(Runtime::default()));
    let mut managed = managed(
        Box::new(presenter),
        Box::new(runtime.clone()),
        Box::new(RecordingWriter::default()),
    );
    let window_id = WindowId(64);
    managed.present(
        window_id,
        Rect::new(5.0, 6.0, 400.0, 200.0),
        StandInContent::Snapshot(None),
    );
    managed.register_snapshot(
        window_id,
        SnapshotTarget {
            target_aspect_ratio: 2.0,
            best_capture_size: Size::new(800.0, 400.0),
        },
    );
    let generation = managed.generation_for(window_id).unwrap();
    runtime
        .borrow()
        .events
        .borrow_mut()
        .push(SnapshotWorkerEvent::Ready {
            window_id,
            generation,
            screenshot: screenshot(3),
        });
    managed.drain_events();
    runtime
        .borrow()
        .events
        .borrow_mut()
        .push(SnapshotWorkerEvent::PermissionDenied {
            window_id,
            generation,
        });
    managed.drain_events();

    assert_eq!(
        presented
            .borrow()
            .last()
            .map(|(_, content)| content.clone()),
        Some(StandInContent::Snapshot(None)),
        "the denied refresh reports no new frame so the presenter keeps the old one"
    );
    assert!(
        dismissed.borrow().is_empty(),
        "a denied refresh must not tear down the stand-in"
    );
}
