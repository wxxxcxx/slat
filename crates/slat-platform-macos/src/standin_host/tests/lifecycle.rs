use super::support::legacy_surface_to_logical;
use super::support::{
    Presenter, RecordingDiagnostics, RecordingWriter, Runtime, managed, managed_with_diagnostics,
    screenshot,
};
use slat_platform_api::SnapshotWorkerEvent;
use slat_platform_api::legacy::{
    Rect, RgbaPixels, Size, SnapshotTarget, StandInContent, StandInPresenter, WindowId,
};
use std::cell::RefCell;
use std::rc::Rc;

#[test]
fn late_events_from_an_older_generation_cannot_replace_the_current_snapshot() {
    let presented = Rc::new(RefCell::new(Vec::new()));
    let dismissed = Rc::new(RefCell::new(Vec::new()));
    let presenter = Presenter {
        events: presented.clone(),
        dismissed,
        ..Presenter::default()
    };
    let runtime = Rc::new(RefCell::new(Runtime::default()));
    let mut managed = managed(
        Box::new(presenter),
        Box::new(runtime.clone()),
        Box::new(RecordingWriter::default()),
    );
    let window_id = WindowId(60);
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
    let first_generation = managed
        .generation_for(legacy_surface_to_logical(window_id))
        .unwrap();
    managed.register_snapshot(
        legacy_surface_to_logical(window_id),
        SnapshotTarget {
            target_aspect_ratio: 1.0,
            best_capture_size: Size::new(500.0, 500.0),
        },
    );
    let second_generation = managed
        .generation_for(legacy_surface_to_logical(window_id))
        .unwrap();
    assert!(second_generation > first_generation);

    runtime.borrow().events.borrow_mut().extend([
        SnapshotWorkerEvent::Ready {
            window_id,
            generation: first_generation,
            screenshot: screenshot(1),
        },
        SnapshotWorkerEvent::Ready {
            window_id,
            generation: second_generation,
            screenshot: screenshot(2),
        },
    ]);
    managed.drain_events();

    let events = presented.borrow();
    assert_eq!(events.len(), 2, "initial present + only current generation");
    assert_eq!(events[1].1, StandInContent::Snapshot(Some(screenshot(2))));
}

#[test]
fn dismiss_invalidates_inflight_work_and_hides_the_stand_in_exactly_once() {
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
    let window_id = WindowId(61);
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

    managed.dismiss(legacy_surface_to_logical(window_id));
    managed.dismiss(legacy_surface_to_logical(window_id));
    runtime
        .borrow()
        .events
        .borrow_mut()
        .push(SnapshotWorkerEvent::Ready {
            window_id,
            generation,
            screenshot: screenshot(9),
        });
    managed.drain_events();

    assert_eq!(dismissed.borrow().as_slice(), &[window_id]);
    assert_eq!(
        presented.borrow().len(),
        1,
        "late frame must not resurrect a dismissed stand-in"
    );
    assert_eq!(
        runtime.borrow().unregistered.borrow().as_slice(),
        &[window_id]
    );
}

#[test]
fn space_switch_pauses_offscreen_snapshots_without_dismissing_and_resumes_with_fresh_capture() {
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
    let window_id = WindowId(63);
    let target = SnapshotTarget {
        target_aspect_ratio: 2.0,
        best_capture_size: Size::new(800.0, 400.0),
    };
    let rect = Rect::new(5.0, 6.0, 400.0, 200.0);

    managed.present(
        legacy_surface_to_logical(window_id),
        rect,
        StandInContent::Snapshot(None),
    );
    managed.register_snapshot(legacy_surface_to_logical(window_id), target);
    let initial_gen = managed
        .generation_for(legacy_surface_to_logical(window_id))
        .unwrap();
    runtime
        .borrow()
        .events
        .borrow_mut()
        .push(SnapshotWorkerEvent::Ready {
            window_id,
            generation: initial_gen,
            screenshot: screenshot(1),
        });
    managed.drain_events();
    assert_eq!(
        presented
            .borrow()
            .last()
            .map(|(_, content)| content.clone()),
        Some(StandInContent::Snapshot(Some(screenshot(1))))
    );

    // Switch to another Space: stand-in must NOT be dismissed, but worker
    // registration pauses and late events while invisible are ignored.
    managed.sync_visibility(&std::collections::BTreeSet::new(), false);
    assert!(dismissed.borrow().is_empty());
    assert_eq!(
        runtime.borrow().unregistered.borrow().as_slice(),
        &[window_id]
    );
    let count_before_hidden = presented.borrow().len();
    runtime
        .borrow()
        .events
        .borrow_mut()
        .push(SnapshotWorkerEvent::Ready {
            window_id,
            generation: initial_gen,
            screenshot: screenshot(99),
        });
    managed.drain_events();
    assert_eq!(presented.borrow().len(), count_before_hidden);

    // Switch back to Space: existing stand-in keeps previous frame
    // immediately, worker re-registers with a fresh generation, and the new
    // screenshot replaces the previous frame.
    managed.sync_visibility(
        &std::collections::BTreeSet::from([legacy_surface_to_logical(window_id)]),
        false,
    );
    let resumed_gen = managed
        .generation_for(legacy_surface_to_logical(window_id))
        .unwrap();
    assert!(resumed_gen > initial_gen);
    assert_eq!(runtime.borrow().registrations.borrow().len(), 2);
    assert!(dismissed.borrow().is_empty());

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
        Some(StandInContent::Snapshot(None)),
        "existing stand-in window keeps its previous frame without re-decoding"
    );

    runtime
        .borrow()
        .events
        .borrow_mut()
        .push(SnapshotWorkerEvent::Ready {
            window_id,
            generation: resumed_gen,
            screenshot: screenshot(2),
        });
    managed.drain_events();
    assert_eq!(
        presented
            .borrow()
            .last()
            .map(|(_, content)| content.clone()),
        Some(StandInContent::Snapshot(Some(screenshot(2))))
    );
    assert!(dismissed.borrow().is_empty());
}

/// Item #170 P3: a `Ready` that lands while no cover is on screen used to be
/// dropped before the frame was stored, because the `presented_rects` gate
/// ran ahead of `last_screenshots.insert`. The image is the newest fact about
/// the window, so a cover presented afterwards must show it, not blank glass.
#[test]
fn a_frame_that_lands_before_the_cover_is_presented_shows_when_it_appears() {
    let presented = Rc::new(RefCell::new(Vec::new()));
    let presenter = Presenter {
        events: presented.clone(),
        ..Presenter::default()
    };
    let runtime = Rc::new(RefCell::new(Runtime::default()));
    let mut managed = managed(
        Box::new(presenter),
        Box::new(runtime.clone()),
        Box::new(RecordingWriter::default()),
    );
    let window_id = WindowId(62);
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
            screenshot: screenshot(5),
        });

    managed.drain_events();
    assert!(
        presented.borrow().is_empty(),
        "there is no cover rect to place the frame on yet"
    );

    managed.present(
        legacy_surface_to_logical(window_id),
        Rect::new(0.0, 0.0, 400.0, 200.0),
        StandInContent::Snapshot(None),
    );

    assert_eq!(
        presented
            .borrow()
            .last()
            .map(|(_, content)| content.clone()),
        Some(StandInContent::Snapshot(Some(screenshot(5))))
    );
}

/// A capture failure with no presented cover must not claim to show a blank
/// placeholder or bypass `ManagedStandIns` to call the platform presenter.
#[test]
fn a_capture_failure_without_a_presented_standin_only_reports_the_cleared_snapshot() {
    let presented = Rc::new(RefCell::new(Vec::new()));
    let presenter = Presenter {
        events: presented.clone(),
        ..Presenter::default()
    };
    let runtime = Rc::new(RefCell::new(Runtime::default()));
    let diagnostics = Rc::new(RefCell::new(Vec::new()));
    let mut managed = managed_with_diagnostics(
        Box::new(presenter),
        Box::new(runtime.clone()),
        Box::new(RecordingWriter::default()),
        Box::new(RecordingDiagnostics(diagnostics.clone())),
    );
    let window_id = WindowId(73);
    let logical = legacy_surface_to_logical(window_id);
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

    assert!(
        presented.borrow().is_empty(),
        "no presenter call is made when no cover is presented: {:?}",
        presented.borrow()
    );
    assert!(
        managed.presented_all().next().is_none(),
        "the host state stays consistent (no presented rect was invented)"
    );
    let diagnostics = diagnostics.borrow();
    assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
    assert_eq!(
        diagnostics[0].message,
        "stand-in capture failed with no presented stand-in"
    );
    assert!(
        !diagnostics[0].message.contains("showing blank placeholder"),
        "the diagnostic does not falsely claim a placeholder is shown"
    );
}

/// A transient capture failure must not blank an already presented stand-in:
/// the last valid snapshot stays on screen and is still the cached picture.
#[test]
fn a_capture_failure_keeps_the_last_snapshot_of_a_presented_standin() {
    let presented = Rc::new(RefCell::new(Vec::new()));
    let presenter = Presenter {
        events: presented.clone(),
        ..Presenter::default()
    };
    let runtime = Rc::new(RefCell::new(Runtime::default()));
    let diagnostics = Rc::new(RefCell::new(Vec::new()));
    let mut managed = managed_with_diagnostics(
        Box::new(presenter),
        Box::new(runtime.clone()),
        Box::new(RecordingWriter::default()),
        Box::new(RecordingDiagnostics(diagnostics.clone())),
    );
    let window_id = WindowId(74);
    let logical = legacy_surface_to_logical(window_id);
    managed.present(
        logical,
        Rect::new(0.0, 0.0, 400.0, 200.0),
        StandInContent::Snapshot(Some(screenshot(7))),
    );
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

    let events = presented.borrow();
    assert_eq!(
        events.len(),
        1,
        "no clear present replaces the last snapshot"
    );
    assert_eq!(
        events[0].1,
        StandInContent::Snapshot(Some(screenshot(7))),
        "the presented picture is still the last valid snapshot"
    );
    assert_eq!(
        managed.presented_content(logical),
        Some(StandInContent::Snapshot(Some(screenshot(7)))),
        "the cached snapshot survives the failure"
    );
    let diagnostics = diagnostics.borrow();
    assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
    assert_eq!(
        diagnostics[0].message,
        "stand-in capture failed; keeping last snapshot"
    );
    assert_eq!(
        diagnostics[0].level,
        slat_platform_api::legacy::DiagnosticLevel::Notice
    );
    assert_eq!(
        diagnostics[0].fields.get("reason").map(String::as_str),
        Some("unavailable")
    );
}

/// The worker repeats `Unavailable` every refresh; a failure episode reports
/// one bounded Notice and a fresh `Ready` re-arms the next episode.
#[test]
fn repeated_capture_failures_report_one_bounded_notice_per_episode() {
    let presented = Rc::new(RefCell::new(Vec::new()));
    let presenter = Presenter {
        events: presented.clone(),
        ..Presenter::default()
    };
    let runtime = Rc::new(RefCell::new(Runtime::default()));
    let diagnostics = Rc::new(RefCell::new(Vec::new()));
    let mut managed = managed_with_diagnostics(
        Box::new(presenter),
        Box::new(runtime.clone()),
        Box::new(RecordingWriter::default()),
        Box::new(RecordingDiagnostics(diagnostics.clone())),
    );
    let window_id = WindowId(77);
    let logical = legacy_surface_to_logical(window_id);
    managed.present(
        logical,
        Rect::new(0.0, 0.0, 400.0, 200.0),
        StandInContent::Snapshot(Some(screenshot(8))),
    );
    managed.register_snapshot(
        logical,
        SnapshotTarget {
            target_aspect_ratio: 2.0,
            best_capture_size: Size::new(800.0, 400.0),
        },
    );
    let generation = managed.generation_for(logical).unwrap();
    for _ in 0..3 {
        runtime
            .borrow()
            .events
            .borrow_mut()
            .push(SnapshotWorkerEvent::Unavailable {
                window_id,
                generation,
            });
        managed.drain_events();
    }
    assert_eq!(diagnostics.borrow().len(), 1, "{diagnostics:?}");

    runtime
        .borrow()
        .events
        .borrow_mut()
        .push(SnapshotWorkerEvent::Ready {
            window_id,
            generation,
            screenshot: screenshot(10),
        });
    managed.drain_events();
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
        diagnostics.borrow().len(),
        2,
        "a fresh frame ends the episode so the next failure is reported once"
    );
}

/// A capture failure with no presented cover still must not delete the cached
/// snapshot for the window: the next present reuses it instead of blank glass.
#[test]
fn a_capture_failure_without_a_presented_standin_keeps_the_cached_snapshot() {
    let presented = Rc::new(RefCell::new(Vec::new()));
    let presenter = Presenter {
        events: presented.clone(),
        ..Presenter::default()
    };
    let runtime = Rc::new(RefCell::new(Runtime::default()));
    let diagnostics = Rc::new(RefCell::new(Vec::new()));
    let mut managed = managed_with_diagnostics(
        Box::new(presenter),
        Box::new(runtime.clone()),
        Box::new(RecordingWriter::default()),
        Box::new(RecordingDiagnostics(diagnostics.clone())),
    );
    let window_id = WindowId(78);
    let logical = legacy_surface_to_logical(window_id);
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
        .push(SnapshotWorkerEvent::Ready {
            window_id,
            generation,
            screenshot: screenshot(11),
        });
    managed.drain_events();
    runtime
        .borrow()
        .events
        .borrow_mut()
        .push(SnapshotWorkerEvent::Unavailable {
            window_id,
            generation,
        });
    managed.drain_events();
    managed.present(
        logical,
        Rect::new(0.0, 0.0, 400.0, 200.0),
        StandInContent::Snapshot(None),
    );
    assert_eq!(
        presented.borrow().last().map(|event| event.1.clone()),
        Some(StandInContent::Snapshot(Some(screenshot(11))))
    );
    let diagnostics = diagnostics.borrow();
    assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
    assert_eq!(
        diagnostics[0].message,
        "stand-in capture failed; keeping last snapshot"
    );
}

/// A fully transparent frame must not overwrite the last visible snapshot. One
/// bounded Notice is reported per blank episode and a visible frame resets it.
#[test]
fn a_blank_or_transparent_ready_keeps_the_last_snapshot_and_reports_once() {
    let presented = Rc::new(RefCell::new(Vec::new()));
    let presenter = Presenter {
        events: presented.clone(),
        ..Presenter::default()
    };
    let runtime = Rc::new(RefCell::new(Runtime::default()));
    let diagnostics = Rc::new(RefCell::new(Vec::new()));
    let mut managed = managed_with_diagnostics(
        Box::new(presenter),
        Box::new(runtime.clone()),
        Box::new(RecordingWriter::default()),
        Box::new(RecordingDiagnostics(diagnostics.clone())),
    );
    let window_id = WindowId(79);
    let logical = legacy_surface_to_logical(window_id);
    managed.present(
        logical,
        Rect::new(0.0, 0.0, 400.0, 200.0),
        StandInContent::Snapshot(Some(screenshot(7))),
    );
    managed.register_snapshot(
        logical,
        SnapshotTarget {
            target_aspect_ratio: 2.0,
            best_capture_size: Size::new(800.0, 400.0),
        },
    );
    let generation = managed.generation_for(logical).unwrap();
    let transparent = || SnapshotWorkerEvent::Ready {
        window_id,
        generation,
        screenshot: slat_platform_api::legacy::WindowScreenshot {
            data: Vec::new(),
            pixel_width: 2,
            pixel_height: 1,
            decoded_rgba: Some(RgbaPixels::new(vec![0u8; 8], 2, 1)),
        },
    };
    for _ in 0..3 {
        runtime.borrow().events.borrow_mut().push(transparent());
        managed.drain_events();
    }
    assert_eq!(presented.borrow().len(), 1, "no present for blank frames");
    assert_eq!(
        managed.presented_content(logical),
        Some(StandInContent::Snapshot(Some(screenshot(7))))
    );
    {
        let diagnostics = diagnostics.borrow();
        assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
        assert_eq!(
            diagnostics[0].fields.get("window").map(String::as_str),
            Some("79")
        );
        assert_eq!(
            diagnostics[0].fields.get("reason").map(String::as_str),
            Some("blank or fully transparent frame")
        );
        assert_eq!(
            diagnostics[0].level,
            slat_platform_api::legacy::DiagnosticLevel::Notice
        );
    }
    runtime
        .borrow()
        .events
        .borrow_mut()
        .push(SnapshotWorkerEvent::Ready {
            window_id,
            generation,
            screenshot: screenshot(9),
        });
    managed.drain_events();
    assert_eq!(
        managed.presented_content(logical),
        Some(StandInContent::Snapshot(Some(screenshot(9))))
    );
    runtime.borrow().events.borrow_mut().push(transparent());
    managed.drain_events();
    assert_eq!(
        diagnostics.borrow().len(),
        2,
        "a visible frame re-arms the next blank episode"
    );
}

/// Dropping an unmanaged window's presented stand-in is diagnostic, so a
/// silent retire can never be the cause of a disappeared cover again.
#[test]
fn retaining_presented_reports_each_retired_window_with_reason() {
    let retired = Rc::new(RefCell::new(Vec::new()));
    let presenter = Presenter {
        retired: retired.clone(),
        ..Presenter::default()
    };
    let diagnostics = Rc::new(RefCell::new(Vec::new()));
    let mut managed = managed_with_diagnostics(
        Box::new(presenter),
        Box::new(Rc::new(RefCell::new(Runtime::default()))),
        Box::new(RecordingWriter::default()),
        Box::new(RecordingDiagnostics(diagnostics.clone())),
    );
    let window_id = WindowId(75);
    let logical = legacy_surface_to_logical(window_id);
    managed.present(
        logical,
        Rect::new(0.0, 0.0, 400.0, 200.0),
        StandInContent::Snapshot(None),
    );

    managed.retain_managed(&std::collections::BTreeSet::new());

    assert_eq!(retired.borrow().as_slice(), &[window_id]);
    let diagnostics = diagnostics.borrow();
    assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
    assert_eq!(
        diagnostics[0].level,
        slat_platform_api::legacy::DiagnosticLevel::Notice
    );
    assert_eq!(
        diagnostics[0].message,
        "stand-in retired; window left management"
    );
    assert_eq!(
        diagnostics[0].fields.get("reason").map(String::as_str),
        Some("window left management")
    );
    assert!(
        diagnostics[0]
            .fields
            .get("window")
            .is_some_and(|window| !window.is_empty()),
        "the diagnostic names the retired window: {:?}",
        diagnostics[0].fields
    );
}

/// A retained window is not retired and produces no diagnostic noise.
#[test]
fn retaining_presented_keeps_still_managed_windows_silent() {
    let retired = Rc::new(RefCell::new(Vec::new()));
    let presenter = Presenter {
        retired: retired.clone(),
        ..Presenter::default()
    };
    let diagnostics = Rc::new(RefCell::new(Vec::new()));
    let mut managed = managed_with_diagnostics(
        Box::new(presenter),
        Box::new(Rc::new(RefCell::new(Runtime::default()))),
        Box::new(RecordingWriter::default()),
        Box::new(RecordingDiagnostics(diagnostics.clone())),
    );
    let window_id = WindowId(76);
    let logical = legacy_surface_to_logical(window_id);
    managed.present(
        logical,
        Rect::new(0.0, 0.0, 400.0, 200.0),
        StandInContent::Snapshot(None),
    );
    let mut keep = std::collections::BTreeSet::new();
    keep.insert(logical);

    managed.retain_managed(&keep);

    assert!(retired.borrow().is_empty());
    assert!(diagnostics.borrow().is_empty());
    assert!(managed.presented(logical).is_some());
}

/// A first capture that is fully transparent must not enter `last_screenshots`
/// or reach the presenter; a later visible frame replaces the blank state.
#[test]
fn a_first_blank_frame_is_skipped_and_a_later_visible_frame_is_presented() {
    let presented = Rc::new(RefCell::new(Vec::new()));
    let presenter = Presenter {
        events: presented.clone(),
        ..Presenter::default()
    };
    let runtime = Rc::new(RefCell::new(Runtime::default()));
    let diagnostics = Rc::new(RefCell::new(Vec::new()));
    let mut managed = managed_with_diagnostics(
        Box::new(presenter),
        Box::new(runtime.clone()),
        Box::new(RecordingWriter::default()),
        Box::new(RecordingDiagnostics(diagnostics.clone())),
    );
    let window_id = WindowId(80);
    let logical = legacy_surface_to_logical(window_id);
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
        .push(SnapshotWorkerEvent::Ready {
            window_id,
            generation,
            screenshot: slat_platform_api::legacy::WindowScreenshot {
                data: Vec::new(),
                pixel_width: 2,
                pixel_height: 1,
                decoded_rgba: Some(RgbaPixels::new(vec![0u8; 8], 2, 1)),
            },
        });
    managed.drain_events();
    assert!(
        managed.cached_screenshot(logical).is_none(),
        "a blank first frame must not enter the screenshot cache"
    );
    assert!(
        presented.borrow().is_empty(),
        "no present for a blank frame"
    );
    {
        let diagnostics = diagnostics.borrow();
        assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
        assert_eq!(
            diagnostics[0].message,
            "stand-in capture returned blank frame; skipping initial write"
        );
    }
    runtime
        .borrow()
        .events
        .borrow_mut()
        .push(SnapshotWorkerEvent::Ready {
            window_id,
            generation,
            screenshot: screenshot(11),
        });
    managed.drain_events();
    assert_eq!(managed.cached_screenshot(logical), Some(&screenshot(11)));
}

/// A deferred snapshot target from background pre-layout does not start the
/// capture worker; becoming visible immediately registers it.
#[test]
fn deferred_snapshot_registration_waits_for_visibility_before_capturing() {
    let runtime = Rc::new(RefCell::new(Runtime::default()));
    let mut managed = managed(
        Box::new(Presenter::default()),
        Box::new(runtime.clone()),
        Box::new(RecordingWriter::default()),
    );
    let window_id = WindowId(81);
    let logical = legacy_surface_to_logical(window_id);
    let target = SnapshotTarget {
        target_aspect_ratio: 2.0,
        best_capture_size: Size::new(800.0, 400.0),
    };
    managed.register_deferred_snapshot(logical, target);
    assert!(
        runtime.borrow().registrations.borrow().is_empty(),
        "deferred registration must not start capture"
    );
    let first_generation = managed.generation_for(logical);
    assert!(first_generation.is_some());
    managed.register_deferred_snapshot(logical, target);
    assert_eq!(
        managed.generation_for(logical),
        first_generation,
        "an identical deferred target keeps its generation"
    );

    managed.sync_visibility(&std::collections::BTreeSet::from([logical]), false);
    let registrations = runtime.borrow().registrations.borrow().clone();
    assert_eq!(registrations.len(), 1, "{registrations:?}");
    assert_eq!(registrations[0].0, window_id);
    assert!(runtime.borrow().unregistered.borrow().is_empty());
}
