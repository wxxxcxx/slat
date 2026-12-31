//! Split Handle drag pauses (split-handle-polish ticket 01): the pointer
//! holds still with the button down while the snapshot worker's own clock
//! delivers a `ResizeRequest` and a `Ready`.
//!
//! These drive the production stand-in wrapper over a frame ledger, so the
//! worker events are really drained on `on_tick` and the frames asserted are
//! the ones the platform received. `axis_point` is shared with
//! [`super::split_handle_drag`].

use super::super::*;
use super::split_handle_drag::axis_point;

/// Build the scripted host with the production stand-in wrapper over a frame
/// ledger, so the snapshot worker's events are really drained on `on_tick`
/// and the frames a viewer would see are the ones the platform received.
fn pausing_drag_host() -> (
    EngineHost<ScriptedDesktop, ScriptedWindowWriter, RecordingDiagnostics>,
    ScriptedWindowWriter,
    Rc<RefCell<RecordingSnapshotRuntime>>,
    Rc<RefCell<Vec<(WindowId, StandInWriteKind, Rect)>>>,
    Rc<RefCell<Vec<(WindowId, Rect)>>>,
    Point,
    bool,
) {
    let scenario = scripted_scenario(&[1, 2]);
    let writer = scenario.writer.clone();
    let snapshots = Rc::new(RefCell::new(RecordingSnapshotRuntime::default()));
    let platform = FrameLedgerPresenter::default();
    let frames = platform.frames.clone();
    let parks = RecordingParkWriter::default();
    let park_writes = parks.parks.clone();
    let managed = StandInHost::new(
        StandInHostPorts {
            presenter: Box::new(platform),
            snapshots: Box::new(snapshots.clone()),
            writer: Box::new(parks),
            window_reading: Box::new(ScriptedDesktop::default()),
            display_reading: Box::new(ScriptedDesktop::default()),
            diagnostics: Box::new(RecordingDiagnostics::new(
                slat_platform_api::legacy::DiagnosticCategory::StandinSpace,
            )),
        },
        500,
    );
    let mut host =
        host_with_scripted_config(scenario, pinned_transition_mechanism_config(), managed);
    host.start();
    host.note_focus_event(Some(WindowId(1)));
    scripted_focus(&ScriptedDesktop::default(), None);
    let _ = host.scheduler.take_for_tick();
    let display = host.target_display().unwrap().visible_frame;
    let tree = current_view(&host.spaces).spine_tree().clone();
    let placement = slat_platform_api::legacy::split_handle_placements(&tree, display)
        .into_iter()
        .find(|placement| {
            tree.find_node(placement.split_id)
                .is_some_and(|node| node.all_leaves().len() == 2)
        })
        .expect("the two-window tree exposes one root Split handle");
    let horizontal =
        placement.orientation == slat_platform_api::legacy::SplitOrientation::Horizontal;
    let centre = Point::new(
        placement.handle_rect.origin.x + placement.handle_rect.size.width / 2.0,
        placement.handle_rect.origin.y + placement.handle_rect.size.height / 2.0,
    );
    (
        host,
        writer,
        snapshots,
        frames,
        park_writes,
        centre,
        horizontal,
    )
}

/// split-handle-polish ticket 01, the mid-drag pause. The user presses the
/// seam, drags, then holds still with the button down. The snapshot worker
/// runs on its own clock, so a `ResizeRequest` and a `Ready` land on the next
/// tick with no pointer event in between. Before the fix the `Ready`
/// re-presented the cover at its pre-drag rect (the cover snapped back) and
/// the `ResizeRequest` parked the real window behind the held gesture.
///
/// Now: (a) the cover stays where the drag left it, (b) no real window is
/// written while the button is down, and (c) the release alone restores the
/// real windows and lifts the suppression.
#[test]
fn a_split_handle_pause_keeps_the_cover_at_the_dragged_frame_until_release() {
    let (mut host, writer, snapshots, frames, parks, centre, horizontal) = pausing_drag_host();

    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: slat_platform_api::legacy::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: centre,
    });
    let drag_point = axis_point(centre, horizontal, -60.0);
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Local,
        point: drag_point,
    });
    let dragged = current_layout_targets(&host);
    let original_rects: BTreeMap<WindowId, Rect> = frames
        .borrow()
        .iter()
        .filter(|(_, kind, _)| *kind == StandInWriteKind::Present)
        .map(|(window, _, rect)| (*window, *rect))
        .collect();
    assert_eq!(original_rects.len(), 2, "the press covered both windows");
    for window in [WindowId(1), WindowId(2)] {
        assert_ne!(
            dragged[&crate::test_support_ids::legacy_surface_to_logical(window)],
            original_rects[&window],
            "precondition: the drag moved the cover away from its original rect"
        );
    }

    // The pause: the worker's clock, not the pointer, delivers these.
    let writes_before_pause = writer.writes().borrow().len();
    parks.borrow_mut().clear();
    let frames_before_pause = frames.borrow().len();
    for window in [WindowId(1), WindowId(2)] {
        let generation = snapshots
            .borrow()
            .last_generation(window)
            .expect("the press registered a capture target");
        snapshots.borrow().queue_resize_request(
            window,
            generation,
            Rect::new(1919.0, 1079.0, 800.0, 400.0),
        );
        snapshots.borrow().queue_ready(window, generation);
    }
    host.on_tick();

    // (b) Nothing reached a real window during the pause.
    assert!(
        parks.borrow().is_empty(),
        "a paused drag must not let the worker park a real window: {:?}",
        parks.borrow()
    );
    assert_eq!(
        writer.writes().borrow().len(),
        writes_before_pause,
        "a paused drag writes no real window through the engine either"
    );
    assert!(
        snapshots
            .borrow()
            .completions
            .borrow()
            .iter()
            .all(|(_, _, completion)| *completion == ResizeCompletion::Deferred),
        "every resize request is answered as deferred, so the worker asks again later"
    );

    // (a) The `Ready` re-presented each cover at the dragged frame, not at
    // the rect the press raised it at.
    let fresh: Vec<(WindowId, Rect)> = frames.borrow()[frames_before_pause..]
        .iter()
        .filter(|(_, kind, _)| *kind == StandInWriteKind::Present)
        .map(|(window, _, rect)| (*window, *rect))
        .collect();
    assert_eq!(fresh.len(), 2, "each cover received its fresh capture");
    for (window, rect) in fresh {
        assert_eq!(
            rect,
            dragged[&crate::test_support_ids::legacy_surface_to_logical(window)],
            "the capture lands on the dragged frame for window {window:?}"
        );
        assert_ne!(
            rect, original_rects[&window],
            "the cover must never be pulled back to its original rect"
        );
    }
    assert!(
        host.split_handle_drag.is_active(),
        "the pause keeps the gesture: only a release or a cancel ends it"
    );
    assert_eq!(
        host.standins
            .parking_suppressed(ParkingSuppressionOwner::SplitHandleFollow)
            .len(),
        2,
        "both followed windows are suppressed for the whole hold"
    );

    // A second pause round is idempotent: the covers stay on the dragged frame.
    for window in [WindowId(1), WindowId(2)] {
        let generation = snapshots.borrow().last_generation(window).unwrap();
        snapshots.borrow().queue_ready(window, generation);
    }
    host.on_tick();
    assert!(
        host.split_handle_drag.is_active() && parks.borrow().is_empty(),
        "another worker frame changes nothing while the button is down"
    );

    // (c) The release is the one event that restores the real windows.
    let writes_before_release = writer.writes().borrow().len();
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Local,
        point: drag_point,
    });
    assert!(!host.split_handle_drag.is_active());
    let release_writes = writer.writes().borrow()[writes_before_release..].to_vec();
    assert!(
        !release_writes.is_empty(),
        "the release lands the real windows on the final slot geometry"
    );
    assert!(
        release_writes.iter().all(|write| write.kind.is_unpark()),
        "the release only Unparks: {release_writes:?}"
    );
    assert!(
        current_layout_targets(&host)
            .iter()
            .all(|(logical, rect)| release_writes.iter().any(|write| {
                crate::test_support_ids::legacy_surface_to_logical(write.window_id) == *logical
                    && write.frame == Some(*rect)
            })),
        "every window lands exactly on its slot frame"
    );

    // With the gesture over the drag's suppression is gone. A fitting
    // release unregisters the snapshot target, so the worker no longer asks
    // for these windows; the fact to pin is the suppression set itself.
    assert!(
        host.standins
            .parking_suppressed(ParkingSuppressionOwner::SplitHandleFollow)
            .is_empty(),
        "the release lifts the drag's parking suppression"
    );
}

/// The drag's suppression is independent of the layout transition set: every
/// loop boundary rewrites that set from the (empty) animated windows while
/// the drag is idle in the presentation's eyes, and none of those rewrites
/// lifts the drag's own suppression.
#[test]
fn split_handle_suppression_survives_the_loop_boundary_that_clears_the_transition_set() {
    let (mut host, _writer, snapshots, _frames, parks, centre, horizontal) = pausing_drag_host();
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: slat_platform_api::legacy::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: centre,
    });
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Local,
        point: axis_point(centre, horizontal, -20.0),
    });
    assert!(
        host.presentation.is_idle(),
        "precondition: a drag runs no layout transition, so the boundary sees an idle presentation"
    );
    // Several boundaries pass while the pointer holds still: each one runs
    // `drain_transition_completions`, whose idle branch rewrites the
    // transition set to empty.
    parks.borrow_mut().clear();
    for _ in 0..3 {
        let generation = snapshots.borrow().last_generation(WindowId(2)).unwrap();
        snapshots.borrow().queue_resize_request(
            WindowId(2),
            generation,
            Rect::new(1919.0, 1079.0, 800.0, 400.0),
        );
        host.on_tick();
    }
    assert!(
        parks.borrow().is_empty(),
        "the drag's suppression outlives the transition-set rewrites: {:?}",
        parks.borrow()
    );
    assert_eq!(
        snapshots.borrow().completions.borrow().len(),
        3,
        "each deferred request is still answered, so the worker never stalls"
    );
}

/// A cancel is the other event that ends the gesture: it lifts the drag's
/// suppression together with the covers, exactly like the release.
#[test]
fn a_cancelled_split_handle_drag_lifts_its_parking_suppression() {
    let (mut host, _writer, _snapshots, _frames, _parks, centre, horizontal) = pausing_drag_host();
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: slat_platform_api::legacy::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: centre,
    });
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Local,
        point: axis_point(centre, horizontal, -20.0),
    });
    host.cancel_all_pointer_interactions();
    assert!(!host.split_handle_drag.is_active());

    assert!(
        host.standins
            .parking_suppressed(ParkingSuppressionOwner::SplitHandleFollow)
            .is_empty(),
        "a cancelled drag leaves no suppression behind"
    );
}
