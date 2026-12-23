use super::super::EngineStandIns;
use super::support::{
    Presenter, RecordingDiagnostics, RecordingWriter, Runtime, managed, managed_with_diagnostics,
    screenshot,
};
use crate::snapshot_worker::SnapshotWorkerEvent;
use crate::test_support_ids::legacy_surface_to_logical;
use spool_domain::{
    DiagnosticLevel, Rect, Size, SnapshotTarget, StandInContent, StandInControl,
    StandInControlState, StandInControlsPresentation, StandInMode, StandInPresenter, WindowId,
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
        legacy_surface_to_logical(window_id),
        Rect::new(0.0, 0.0, 400.0, 200.0),
        StandInContent::Snapshot(Some(screenshot(4))),
    );
    managed.register_snapshot(legacy_surface_to_logical(window_id), target);

    assert_eq!(
        managed.presented_standins(),
        vec![(legacy_surface_to_logical(window_id), WindowId(1_070))],
        "the engine window maps to the platform window Spool owns"
    );
    assert_eq!(
        managed.standin_content(legacy_surface_to_logical(window_id)),
        Some(StandInContent::Snapshot(Some(screenshot(4)))),
        "the last screenshot is capturable before dismiss clears it"
    );
    assert_eq!(
        managed.standin_snapshot_target(legacy_surface_to_logical(window_id)),
        Some(target)
    );

    managed.dismiss(legacy_surface_to_logical(window_id));

    assert!(managed.presented_standins().is_empty());
    assert_eq!(
        managed.standin_content(legacy_surface_to_logical(window_id)),
        None
    );
    assert_eq!(
        managed.standin_snapshot_target(legacy_surface_to_logical(window_id)),
        None
    );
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
        legacy_surface_to_logical(window_id),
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
    managed.set_controls_visible(legacy_surface_to_logical(window_id), true);
    managed.present_controls(legacy_surface_to_logical(window_id), presentation.clone());
    managed.set_controls_visible(legacy_surface_to_logical(window_id), false);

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
        legacy_surface_to_logical(window_id),
        Rect::new(5.0, 6.0, 400.0, 200.0),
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
            StandInContent::Snapshot(Some(screenshot(7))),
        ],
        "a denied capture never sends a clear and a later frame supplies content"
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
        legacy_surface_to_logical(window_id),
        Rect::new(5.0, 6.0, 400.0, 200.0),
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
        Some(StandInContent::Snapshot(Some(screenshot(3)))),
        "the denied refresh keeps the existing screenshot instead of blanking the cover"
    );
    assert_eq!(
        managed.standin_content(legacy_surface_to_logical(window_id)),
        Some(StandInContent::Snapshot(Some(screenshot(3)))),
        "the host cache still holds the last valid screenshot after the failure"
    );
    assert!(
        dismissed.borrow().is_empty(),
        "a denied refresh must not tear down the stand-in"
    );
}

/// Item #170: dismissal is a hide, not a destroy. The real window still
/// exists, so the next present before a fresh capture must show the picture
/// the dismissed cover had.
#[test]
fn dismiss_hides_and_keeps_the_last_screenshot_for_the_next_present() {
    let presented = Rc::new(RefCell::new(Vec::new()));
    let dismissed = Rc::new(RefCell::new(Vec::new()));
    let retired = Rc::new(RefCell::new(Vec::new()));
    let presenter = Presenter {
        events: presented.clone(),
        dismissed: dismissed.clone(),
        retired: retired.clone(),
        ..Presenter::default()
    };
    let mut managed = managed(
        Box::new(presenter),
        Box::new(Rc::new(RefCell::new(Runtime::default()))),
        Box::new(RecordingWriter::default()),
    );
    let window_id = WindowId(80);
    let rect = Rect::new(0.0, 0.0, 400.0, 200.0);
    managed.present(
        legacy_surface_to_logical(window_id),
        rect,
        StandInContent::Snapshot(Some(screenshot(4))),
    );

    managed.dismiss(legacy_surface_to_logical(window_id));
    managed.present(
        legacy_surface_to_logical(window_id),
        rect,
        StandInContent::Snapshot(None),
    );

    assert_eq!(
        presented
            .borrow()
            .last()
            .map(|(_, content)| content.clone()),
        Some(StandInContent::Snapshot(Some(screenshot(4)))),
        "a present without a fresh capture reuses the dismissed cover's picture"
    );
    assert_eq!(dismissed.borrow().as_slice(), &[window_id]);
    assert!(
        retired.borrow().is_empty(),
        "dismiss never destroys the proxy"
    );
}

/// Item #170: the ADR-0024 wrong-Space rebuild retires the proxy explicitly,
/// because a resident window cannot be re-bound to another Space.
#[test]
fn a_space_rebuild_retires_the_proxy_instead_of_hiding_it() {
    let dismissed = Rc::new(RefCell::new(Vec::new()));
    let retired = Rc::new(RefCell::new(Vec::new()));
    let presenter = Presenter {
        dismissed: dismissed.clone(),
        retired: retired.clone(),
        ..Presenter::default()
    };
    let mut managed = managed(
        Box::new(presenter),
        Box::new(Rc::new(RefCell::new(Runtime::default()))),
        Box::new(RecordingWriter::default()),
    );
    let window_id = WindowId(81);
    managed.present(
        legacy_surface_to_logical(window_id),
        Rect::new(0.0, 0.0, 400.0, 200.0),
        StandInContent::Snapshot(Some(screenshot(5))),
    );
    // The rebuild path captures the content before it retires; that captured
    // picture is what the new Space's cover re-presents.
    let kept = managed.standin_content(legacy_surface_to_logical(window_id));

    managed.retire(legacy_surface_to_logical(window_id));

    assert_eq!(
        kept,
        Some(StandInContent::Snapshot(Some(screenshot(5)))),
        "the wrong-Space rebuild keeps the picture it captured before retire"
    );
    assert_eq!(retired.borrow().as_slice(), &[window_id]);
    assert!(
        dismissed.borrow().is_empty(),
        "a retire is not a dismiss: the window is destroyed, not hidden"
    );
    assert!(
        EngineStandIns::proxy_inventory(&managed).proxies.is_empty(),
        "retire drops the resident proxy"
    );
}

/// Item #170: only a window that left management loses its picture. A pause
/// or a Space rebuild keeps it, so the next cover is never blank glass.
#[test]
fn a_window_that_leaves_management_retires_and_forgets_its_picture() {
    let retired = Rc::new(RefCell::new(Vec::new()));
    let presented = Rc::new(RefCell::new(Vec::new()));
    let presenter = Presenter {
        events: presented.clone(),
        retired: retired.clone(),
        ..Presenter::default()
    };
    let mut managed = managed(
        Box::new(presenter),
        Box::new(Rc::new(RefCell::new(Runtime::default()))),
        Box::new(RecordingWriter::default()),
    );
    let window_id = WindowId(82);
    let rect = Rect::new(0.0, 0.0, 400.0, 200.0);
    managed.present(
        legacy_surface_to_logical(window_id),
        rect,
        StandInContent::Snapshot(Some(screenshot(6))),
    );

    managed.retain_presented(&std::collections::BTreeSet::new());
    managed.present(
        legacy_surface_to_logical(window_id),
        rect,
        StandInContent::Snapshot(None),
    );

    assert_eq!(retired.borrow().as_slice(), &[window_id]);
    assert_eq!(
        presented
            .borrow()
            .last()
            .map(|(_, content)| content.clone()),
        Some(StandInContent::Snapshot(None)),
        "a window that left management must not reuse its old picture"
    );
}

#[test]
fn mode_switches_reach_the_presenter_without_retiring_the_proxy() {
    let presenter = Presenter::default();
    let modes = presenter.modes.clone();
    let retired = presenter.retired.clone();
    let events = presenter.events.clone();
    let mut managed = managed(
        Box::new(presenter),
        Box::new(Rc::new(RefCell::new(Runtime::default()))),
        Box::new(RecordingWriter::default()),
    );
    let logical = legacy_surface_to_logical(WindowId(90));
    let rect = Rect::new(0.0, 0.0, 400.0, 200.0);
    managed.present(logical, rect, StandInContent::Snapshot(Some(screenshot(1))));
    managed.set_mode(logical, StandInMode::Transition);
    managed.present(logical, rect, StandInContent::Snapshot(None));
    managed.set_mode(logical, StandInMode::Resident);

    assert_eq!(
        modes.borrow().as_slice(),
        &[
            (WindowId(90), StandInMode::Transition),
            (WindowId(90), StandInMode::Resident),
        ]
    );
    assert!(retired.borrow().is_empty(), "mode changes never retire");
    assert_eq!(events.borrow().len(), 2, "mode changes add no present");
}

#[test]
fn capture_failure_records_a_visible_diagnostic_and_clears_the_picture_cache() {
    let presented = Rc::new(RefCell::new(Vec::new()));
    let presenter = Presenter {
        events: presented.clone(),
        ..Presenter::default()
    };
    let diagnostics = Rc::new(RefCell::new(Vec::new()));
    let runtime = Rc::new(RefCell::new(Runtime::default()));
    let mut managed = managed_with_diagnostics(
        Box::new(presenter),
        Box::new(runtime.clone()),
        Box::new(RecordingWriter::default()),
        Box::new(RecordingDiagnostics(diagnostics.clone())),
    );
    let window_id = WindowId(91);
    let logical = legacy_surface_to_logical(window_id);
    let rect = Rect::new(0.0, 0.0, 400.0, 200.0);
    managed.present(logical, rect, StandInContent::Snapshot(Some(screenshot(9))));
    managed.register_snapshot(
        logical,
        SnapshotTarget {
            target_aspect_ratio: 2.0,
            best_capture_size: Size::new(800.0, 400.0),
        },
    );
    let generation = managed.generation_for(logical).unwrap();
    runtime
        .borrow()
        .events
        .borrow_mut()
        .push(SnapshotWorkerEvent::Unavailable {
            window_id,
            generation,
        });
    managed.drain_events();

    assert_eq!(
        presented
            .borrow()
            .last()
            .map(|(_, content)| content.clone()),
        Some(StandInContent::Snapshot(Some(screenshot(9))))
    );
    {
        let diagnostics = diagnostics.borrow();
        assert_eq!(diagnostics.len(), 1);
        assert!(diagnostics[0].level >= DiagnosticLevel::Notice);
        assert_eq!(
            diagnostics[0].fields.get("reason").map(String::as_str),
            Some("unavailable")
        );
        assert_eq!(
            diagnostics[0].message,
            "stand-in capture failed; keeping last snapshot"
        );
    }
    managed.dismiss(logical);
    managed.present(logical, rect, StandInContent::Snapshot(None));
    assert_eq!(
        presented
            .borrow()
            .last()
            .map(|(_, content)| content.clone()),
        Some(StandInContent::Snapshot(Some(screenshot(9)))),
        "the last valid screenshot survives for a later present to reuse"
    );
}

#[test]
fn first_present_captures_fresh_screenshot_before_covering() {
    let presented = Rc::new(RefCell::new(Vec::new()));
    let presenter = Presenter {
        events: presented.clone(),
        ..Presenter::default()
    };
    let runtime = Rc::new(RefCell::new(Runtime::default()));
    let window_id = WindowId(88);
    let logical = legacy_surface_to_logical(window_id);
    runtime
        .borrow()
        .immediate_captures
        .borrow_mut()
        .insert(window_id, screenshot(7));
    let mut managed = managed(
        Box::new(presenter),
        Box::new(runtime.clone()),
        Box::new(RecordingWriter::default()),
    );
    let rect = Rect::new(0.0, 0.0, 500.0, 400.0);

    managed.present(logical, rect, StandInContent::Snapshot(None));

    assert_eq!(
        runtime.borrow().immediate_capture_calls.borrow().as_slice(),
        &[window_id],
        "first cover synchronously requests a fresh capture before the real window parks"
    );
    assert_eq!(
        presented
            .borrow()
            .last()
            .map(|(_, content)| content.clone()),
        Some(StandInContent::Snapshot(Some(screenshot(7)))),
        "the cover receives the fresh screenshot on its very first present"
    );
    assert_eq!(
        managed.standin_content(logical),
        Some(StandInContent::Snapshot(Some(screenshot(7))))
    );
}
