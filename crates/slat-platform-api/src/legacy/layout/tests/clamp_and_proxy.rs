use super::support::{fixture, run};
use crate::legacy::layout::{
    CLAMPED_RETRY_LIMIT, LayoutEffect, LayoutMemory, LayoutMemoryExt, MismatchProgress,
    evaluate_layout_effect, evaluate_placement_with_limits,
};
use crate::legacy::{LogicalWindowId, Point, Rect, SnapshotTarget, WindowLimits};
use slat_core::{LayoutConfig, PlacementOutcome};

#[test]
fn manual_reconcile_rearms_a_clamped_window() {
    let id = LogicalWindowId(5_300_003);
    let mut fixture = fixture(id, WindowLimits::unconstrained());
    fixture.state.borrow_mut().clamped_width = Some(930.0);
    let mut memory = LayoutMemory::default();

    for _ in 0..=crate::legacy::layout::CLAMPED_RETRY_LIMIT {
        run(&mut fixture, &mut memory);
    }
    assert_eq!(
        fixture.state.borrow().writes.len(),
        crate::legacy::layout::CLAMPED_RETRY_LIMIT,
        "the episode has stopped rewriting"
    );

    fixture.state.borrow_mut().clamped_width = None;
    memory.rearm_clamped_windows();
    let report = run(&mut fixture, &mut memory);

    assert_eq!(report.writes, 1);
    assert_eq!(
        fixture.state.borrow().windows[&id].frame,
        Some(Rect::new(12.0, 12.0, 976.0, 776.0)),
        "the pass after the manual re-arm must correct the frame"
    );
}

#[test]
fn a_clamped_window_starts_over_when_its_target_changes() {
    let id = LogicalWindowId(5_300_015);
    let mut fixture = fixture(id, WindowLimits::unconstrained());
    fixture.state.borrow_mut().clamped_width = Some(930.0);
    let mut memory = LayoutMemory::default();

    for _ in 0..=crate::legacy::layout::CLAMPED_RETRY_LIMIT {
        run(&mut fixture, &mut memory);
    }
    let writes_before = fixture.state.borrow().writes.len();

    fixture.screen = Rect::new(0.0, 0.0, 1100.0, 800.0);
    let report = run(&mut fixture, &mut memory);

    assert_eq!(report.writes, 1, "a new target is progress and rewrites");
    assert_eq!(fixture.state.borrow().writes.len(), writes_before + 1);
    assert!(report.clamped_windows.is_empty());
}

#[test]
fn a_clamped_window_starts_over_when_the_application_moves_it() {
    let id = LogicalWindowId(5_300_016);
    let mut fixture = fixture(id, WindowLimits::unconstrained());
    fixture.state.borrow_mut().clamped_width = Some(930.0);
    let mut memory = LayoutMemory::default();

    for _ in 0..=crate::legacy::layout::CLAMPED_RETRY_LIMIT {
        run(&mut fixture, &mut memory);
    }
    let writes_before = fixture.state.borrow().writes.len();

    fixture
        .state
        .borrow_mut()
        .windows
        .get_mut(&id)
        .unwrap()
        .frame = Some(Rect::new(100.0, 100.0, 930.0, 776.0));
    let report = run(&mut fixture, &mut memory);

    assert_eq!(
        report.writes, 1,
        "a changed readback is a new geometry fact, so the window is retried"
    );
    assert_eq!(fixture.state.borrow().writes.len(), writes_before + 1);
    assert!(report.clamped_windows.is_empty());
}

#[test]
fn a_clamped_window_stays_stopped_when_the_readback_only_jitters() {
    let id = LogicalWindowId(5_300_017);
    let mut fixture = fixture(id, WindowLimits::unconstrained());
    fixture.state.borrow_mut().clamped_width = Some(930.0);
    let mut memory = LayoutMemory::default();
    let target = fixture.tree.compute_layout(fixture.screen)[&fixture.tree.all_leaves()[0].0];

    for _ in 0..=crate::legacy::layout::CLAMPED_RETRY_LIMIT {
        run(&mut fixture, &mut memory);
    }
    let writes_before = fixture.state.borrow().writes.len();

    // The application answers with the same clamp, off by less than the
    // layout tolerances. That is not a new geometry fact: a window the
    // application quantizes to its own grid would otherwise restart the
    // episode on every pass and never reach the bound.
    fixture
        .state
        .borrow_mut()
        .windows
        .get_mut(&id)
        .unwrap()
        .frame = Some(Rect::new(
        target.origin.x + crate::legacy::layout::ORIGIN_TOLERANCE - 0.5,
        target.origin.y,
        930.0 + crate::legacy::layout::SIZE_TOLERANCE - 0.5,
        target.size.height,
    ));
    let report = run(&mut fixture, &mut memory);

    assert_eq!(
        report.writes, 0,
        "sub-tolerance jitter is the same answer, not progress"
    );
    assert_eq!(fixture.state.borrow().writes.len(), writes_before);
    assert_eq!(report.clamped_windows, vec![id]);
}

#[test]
fn a_parked_window_stays_stopped_when_only_its_size_changes() {
    let id = LogicalWindowId(5_300_018);
    let mut memory = LayoutMemory::default();
    let effect = crate::legacy::layout::LayoutEffect::ParkedRealWindow {
        offscreen_rect: Rect::new(-700.0, -600.0, 640.0, 480.0),
    };

    for _ in 0..crate::legacy::layout::CLAMPED_RETRY_LIMIT {
        assert!(matches!(
            memory.record_mismatch(id, effect, Some(effect.frame())),
            crate::legacy::layout::MismatchProgress::Retry { .. }
                | crate::legacy::layout::MismatchProgress::Clamped { .. }
        ));
    }
    assert!(matches!(
        memory.record_mismatch(id, effect, Some(effect.frame())),
        crate::legacy::layout::MismatchProgress::Clamped { .. }
    ));

    // The capture worker owns a parked window's size, so a size-only change
    // is not progress on the write the engine is repeating.
    let observed =
        memory.record_mismatch(id, effect, Some(Rect::new(-700.0, -600.0, 713.0, 624.0)));
    assert!(
        matches!(observed, MismatchProgress::Clamped { streak, .. } if streak == CLAMPED_RETRY_LIMIT),
        "a size-only change must not restart a parked window's episode, and the streak stays bounded: {observed:?}"
    );

    // Moving the parked window is progress and starts the episode over.
    let moved = memory.record_mismatch(id, effect, Some(Rect::new(-650.0, -600.0, 713.0, 624.0)));
    assert!(matches!(
        moved,
        crate::legacy::layout::MismatchProgress::Retry { streak: 1 }
    ));
}

#[test]
fn snapshot_proxy_uses_the_container_ratio_and_offscreen_anchor() {
    let screen = Rect::new(0.0, 0.0, 1920.0, 1080.0);
    let config = LayoutConfig::default();
    let limits = WindowLimits {
        min_width: Some(500.0),
        min_height: Some(400.0),
        ..WindowLimits::unconstrained()
    };

    let snapshot = evaluate_layout_effect(
        limits,
        None,
        Rect::new(100.0, 100.0, 300.0, 300.0),
        screen,
        &config,
    )
    .0;
    let LayoutEffect::SnapshotProxy {
        proxy_rect,
        offscreen_rect,
        target_aspect_ratio,
        best_capture_size,
    } = snapshot
    else {
        panic!("expected snapshot proxy, got {snapshot:?}");
    };
    assert_eq!(proxy_rect, Rect::new(100.0, 100.0, 300.0, 300.0));
    assert_eq!(target_aspect_ratio, 1.0);
    assert_eq!(best_capture_size, crate::legacy::Size::new(500.0, 500.0));
    assert_eq!(offscreen_rect.origin, Point::new(1919.0, 1079.0));

    // A container below the old icon-only threshold still renders the same
    // snapshot proxy and keeps its capture target.
    let small = evaluate_layout_effect(
        limits,
        None,
        Rect::new(50.0, 50.0, 150.0, 120.0),
        screen,
        &config,
    )
    .0;
    assert_eq!(
        small,
        LayoutEffect::SnapshotProxy {
            proxy_rect: Rect::new(50.0, 50.0, 150.0, 120.0),
            offscreen_rect: Rect::new(1919.0, 1079.0, 500.0, 400.0),
            target_aspect_ratio: 1.25,
            best_capture_size: crate::legacy::Size::new(500.0, 400.0),
        }
    );
}

#[test]
fn memory_projects_a_snapshot_target_only_while_the_window_is_a_proxy() {
    let window_id = LogicalWindowId(1);
    let mut memory = LayoutMemory::default();
    memory.record_applied(
        window_id,
        crate::legacy::layout::LayoutEffect::SnapshotProxy {
            proxy_rect: Rect::new(100.0, 100.0, 300.0, 200.0),
            offscreen_rect: Rect::new(1919.0, 1079.0, 500.0, 400.0),
            target_aspect_ratio: 1.5,
            best_capture_size: crate::legacy::Size::new(600.0, 400.0),
        },
    );
    assert_eq!(
        memory.projected_snapshot_target(window_id),
        Some(SnapshotTarget {
            target_aspect_ratio: 1.5,
            best_capture_size: crate::legacy::Size::new(600.0, 400.0),
        })
    );

    memory.record_applied(
        window_id,
        crate::legacy::layout::LayoutEffect::PlaceRealWindow(Rect::new(100.0, 100.0, 300.0, 200.0)),
    );
    assert_eq!(memory.projected_snapshot_target(window_id), None);
    assert_eq!(memory.projected_snapshot_target(LogicalWindowId(2)), None);
}

#[test]
fn a_container_within_eight_points_of_the_minimum_stays_centered() {
    let state = evaluate_placement_with_limits(
        WindowLimits {
            min_width: Some(360.0),
            min_height: Some(240.0),
            ..WindowLimits::unconstrained()
        },
        None,
        Rect::new(100.0, 100.0, 352.5, 443.0),
    );

    assert_eq!(
        state,
        PlacementOutcome::Centered {
            frame: Rect::new(96.25, 100.0, 360.0, 443.0),
            container_rect: Rect::new(100.0, 100.0, 352.5, 443.0),
        }
    );
}

#[test]
fn proxy_offscreen_anchor_obeys_each_configured_corner() {
    let size = crate::legacy::Size::new(400.0, 300.0);
    let screen = Rect::new(10.0, 20.0, 1000.0, 800.0);
    assert_eq!(
        crate::legacy::layout::calculate_offscreen_rect(
            size,
            screen,
            slat_core::OffscreenCorner::BottomRight
        ),
        Rect::new(1009.0, 819.0, 400.0, 300.0)
    );
    assert_eq!(
        crate::legacy::layout::calculate_offscreen_rect(
            size,
            screen,
            slat_core::OffscreenCorner::BottomLeft
        ),
        Rect::new(-389.0, 819.0, 400.0, 300.0)
    );
    assert_eq!(
        crate::legacy::layout::calculate_offscreen_rect(
            size,
            screen,
            slat_core::OffscreenCorner::Right
        ),
        Rect::new(1009.0, 270.0, 400.0, 300.0)
    );
    assert_eq!(
        crate::legacy::layout::calculate_offscreen_rect(
            size,
            screen,
            slat_core::OffscreenCorner::Left
        ),
        Rect::new(-389.0, 270.0, 400.0, 300.0)
    );
}

#[test]
fn a_clamped_proxy_restore_retains_the_resident_standin() {
    let id = LogicalWindowId(5_300_201);
    let mut fixture = fixture(
        id,
        WindowLimits {
            min_width: Some(1500.0),
            min_height: Some(1200.0),
            ..WindowLimits::unconstrained()
        },
    );
    let mut memory = LayoutMemory::default();
    run(&mut fixture, &mut memory);
    assert!(
        memory.has_standin_proxy(id),
        "the oversized window rests behind a resident stand-in"
    );
    let presentations = fixture.standins.presentations.borrow().len();
    fixture
        .state
        .borrow_mut()
        .limits
        .insert(id, WindowLimits::unconstrained());
    fixture.state.borrow_mut().clamped_width = Some(930.0);

    let first = run(&mut fixture, &mut memory);
    assert_eq!(first.writes, 1);
    assert!(
        fixture.standins.faded.borrow().is_empty(),
        "an unconfirmed/clamped placement must not fade the stand-in"
    );
    assert!(fixture.standins.dismissals.borrow().is_empty());
    assert!(memory.has_standin_proxy(id));
    assert_eq!(fixture.standins.presentations.borrow().len(), presentations);
    assert!(
        fixture.diagnostics.events.borrow().iter().any(|event| {
            event.level == crate::legacy::DiagnosticLevel::Notice
                && event.message.contains("stand-in retained")
        }),
        "the retained stand-in transition is diagnosed"
    );

    let mut clamped = false;
    for _ in 0..crate::legacy::layout::CLAMPED_RETRY_LIMIT {
        let report = run(&mut fixture, &mut memory);
        if report.clamped_windows.contains(&id) {
            clamped = true;
            break;
        }
    }
    assert!(clamped, "the repeated clamp reaches the bounded stop");
    assert!(
        fixture.standins.faded.borrow().is_empty()
            && fixture.standins.dismissals.borrow().is_empty(),
        "the resident stand-in stays presented through the clamp episode"
    );
    assert!(memory.has_standin_proxy(id));
    assert!(
        fixture.diagnostics.events.borrow().iter().any(|event| {
            event.level == crate::legacy::DiagnosticLevel::Notice
                && event.message.contains("application-clamped")
        }),
        "the clamp episode carries a bounded retention notice"
    );
}

#[test]
fn a_landed_proxy_restore_still_fades_the_resident_standin() {
    let id = LogicalWindowId(5_300_202);
    let mut fixture = fixture(
        id,
        WindowLimits {
            min_width: Some(1500.0),
            min_height: Some(1200.0),
            ..WindowLimits::unconstrained()
        },
    );
    let mut memory = LayoutMemory::default();
    run(&mut fixture, &mut memory);
    assert!(memory.has_standin_proxy(id));

    fixture
        .state
        .borrow_mut()
        .limits
        .insert(id, WindowLimits::unconstrained());
    let report = run(&mut fixture, &mut memory);

    assert_eq!(report.writes, 1);
    assert_eq!(fixture.standins.faded.borrow().as_slice(), &[(id, 500)]);
    assert!(fixture.standins.dismissals.borrow().contains(&id));
    assert!(matches!(
        memory.applied(id),
        Some(crate::legacy::layout::LayoutEffect::PlaceRealWindow(_))
    ));
}
