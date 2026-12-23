//! Restoring a Maximize target that entered its mode behind a stand-in or
//! parked offscreen.

use super::support::{Fixture, fixture};
use crate::layout::{
    LayoutEffect, LayoutMemory, LayoutWindowReason, LayoutWindowStatus, MaximizeExitPlacement,
    TransitionKind, apply_maximize_layout, maximize_target_rect,
};
use crate::{LogicalWindowId, Rect, StandInContent, StandInPresenter, WindowLimits};
use std::collections::BTreeMap;

fn maximize_rect(screen: Rect, config: &crate::LayoutConfig) -> Rect {
    maximize_target_rect(screen, config.space_padding, config.container_padding)
}

fn set_live_frame(fixture: &Fixture, id: LogicalWindowId, frame: Rect) {
    let mut state = fixture.state.borrow_mut();
    state.windows.get_mut(&id).unwrap().frame = Some(frame);
}

#[test]
fn maximize_entry_restores_a_proxy_target_and_hands_its_cover_to_the_landing_check() {
    let id = LogicalWindowId(5_400_703);
    let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
    let mut fixture = fixture(id, WindowLimits::unconstrained());
    fixture.screen = screen;
    fixture.tree = crate::ContainerTree::new(crate::LayoutConfig {
        layout_transition_animation: true,
        layout_transition_duration_ms: 300,
        ..crate::LayoutConfig::default()
    });
    let proxy_rect = Rect::new(500.0, 400.0, 640.0, 480.0);
    let offscreen_rect = crate::layout::calculate_offscreen_rect(
        crate::Size::new(640.0, 480.0),
        screen,
        crate::OffscreenCorner::BottomRight,
    );
    set_live_frame(&fixture, id, offscreen_rect);
    let mut memory = LayoutMemory::default();
    memory.record_applied(
        id,
        LayoutEffect::SnapshotProxy {
            proxy_rect,
            offscreen_rect,
            target_aspect_ratio: 4.0 / 3.0,
            best_capture_size: crate::Size::new(640.0, 480.0),
        },
    );
    fixture.state.borrow_mut().events.clear();
    let mut parked_return_frames = BTreeMap::new();

    // The record's flags are the entry truth; Layout Memory alone must restore
    // the target too, because a retry writes the record once.
    let report = apply_maximize_layout(
        crate::layout::MaximizeLayoutContext {
            window_ids: &[id],
            target: id,
            target_was_proxy: false,
            screen_bounds: screen,
            config: &fixture.tree.config,
            desktop: &fixture.desktop,
            writer: &fixture.writer,
            diagnostics: &fixture.diagnostics,
            parked_return_frames: &mut parked_return_frames,
        },
        &mut memory,
        &mut fixture.standins,
    );

    let expected = maximize_rect(screen, &fixture.tree.config);
    // Item #167: the covered target's visible face is its cover, so the pass
    // hands the enlarge to a cover flight instead of writing the real window.
    // Writing it here would expose it past the still-small cover.
    assert_eq!(
        fixture.state.borrow().windows[&id].frame,
        Some(offscreen_rect),
        "the real window stays parked while its cover flies"
    );
    assert!(
        fixture.standins.reveals.borrow().is_empty(),
        "nothing raises the real window over its cover"
    );
    assert!(
        fixture.standins.dismissals.borrow().is_empty(),
        "the cover leaves at the flight's endpoint, never from this pass"
    );
    assert!(report.standin_dismissals.is_empty());
    assert_eq!(
        report.standin_cover_flights.as_slice(),
        [crate::StandInCoverFlight {
            window_id: id,
            from: proxy_rect,
            to: expected,
            intent: crate::FlightIntent::Land,
        }],
        "the cover flies from its proxy rect to the Maximize target"
    );
    assert_eq!(
        fixture.state.borrow().events,
        ["read:limits:5400703", "read:frame:5400703"].map(str::to_owned)
    );
    // The endpoint write belongs to the cover flight, so the pass books no
    // write; the endpoint is the same two-leg landing every covered flight
    // uses (ADR-0021 cover → flight → land).
    assert_eq!(report.writes, 0, "the cover flight owns the write");
    let result = report.window_results.first().expect("the target reported");
    assert_eq!(result.window_id, id);
    assert_eq!(result.transition.kind, TransitionKind::Instant);
    assert_eq!(result.transition.from, Some(offscreen_rect));
    assert_eq!(result.transition.to, expected);
    assert_eq!(
        result.status.clone(),
        LayoutWindowStatus::Written(LayoutWindowReason::TargetChanged)
    );
    assert!(
        !memory.parks_real_window(id),
        "the placement replaces the proxy in the record"
    );
    assert_eq!(
        memory.last_applied.get(&id),
        Some(&LayoutEffect::PlaceRealWindow(expected))
    );
}

#[test]
fn maximize_entry_unparks_a_target_an_earlier_layout_parked() {
    let id = LogicalWindowId(5_400_704);
    let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
    let mut fixture = fixture(id, WindowLimits::unconstrained());
    fixture.screen = screen;
    let offscreen_rect = crate::layout::calculate_offscreen_rect(
        crate::Size::new(640.0, 480.0),
        screen,
        crate::OffscreenCorner::BottomRight,
    );
    let mut memory = LayoutMemory::default();
    memory.record_applied(id, LayoutEffect::ParkedRealWindow { offscreen_rect });
    fixture.state.borrow_mut().events.clear();
    let mut parked_return_frames = BTreeMap::new();

    let report = apply_maximize_layout(
        crate::layout::MaximizeLayoutContext {
            window_ids: &[id],
            target: id,
            target_was_proxy: false,
            screen_bounds: screen,
            config: &fixture.tree.config,
            desktop: &fixture.desktop,
            writer: &fixture.writer,
            diagnostics: &fixture.diagnostics,
            parked_return_frames: &mut parked_return_frames,
        },
        &mut memory,
        &mut fixture.standins,
    );

    let expected = maximize_rect(screen, &fixture.tree.config);
    assert_eq!(
        fixture.state.borrow().windows[&id].frame,
        Some(expected),
        "a parked target is restored onto the Maximize frame, not left offscreen"
    );
    assert!(
        fixture.standins.reveals.borrow().is_empty(),
        "a parked target has no cover to raise over"
    );
    assert_eq!(report.writes, 1);
    assert_eq!(
        report
            .window_results
            .first()
            .map(|result| result.status.clone()),
        Some(LayoutWindowStatus::Written(
            LayoutWindowReason::TargetChanged
        ))
    );
    assert!(!memory.parks_real_window(id));
}

#[test]
fn maximize_entry_restores_a_recorded_proxy_target_and_stops_rewriting_it() {
    let id = LogicalWindowId(5_400_705);
    let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
    let mut fixture = fixture(id, WindowLimits::unconstrained());
    fixture.screen = screen;
    let offscreen_rect = crate::layout::calculate_offscreen_rect(
        crate::Size::new(640.0, 480.0),
        screen,
        crate::OffscreenCorner::BottomRight,
    );
    // The record alone holds the cover fact here: Layout Memory already lost
    // the proxy, which is exactly what a second Maximize pass sees.
    let mut memory = LayoutMemory::default();
    memory.record_applied(id, LayoutEffect::ParkedRealWindow { offscreen_rect });
    let mut parked_return_frames = BTreeMap::new();

    let first = apply_maximize_layout(
        crate::layout::MaximizeLayoutContext {
            window_ids: &[id],
            target: id,
            target_was_proxy: true,
            screen_bounds: screen,
            config: &fixture.tree.config,
            desktop: &fixture.desktop,
            writer: &fixture.writer,
            diagnostics: &fixture.diagnostics,
            parked_return_frames: &mut parked_return_frames,
        },
        &mut memory,
        &mut fixture.standins,
    );
    let expected = maximize_rect(screen, &fixture.tree.config);
    assert_eq!(fixture.state.borrow().windows[&id].frame, Some(expected));
    // No presented cover to read a visible face from: the placement writes the
    // target directly and the remembered dismissal drops whatever cover is up.
    assert!(fixture.standins.reveals.borrow().is_empty());
    assert_eq!(first.standin_dismissals.as_slice(), [id]);
    assert!(first.standin_cover_flights.is_empty());

    // A later pass of the same mode must see a restored target, not a window
    // that still owes a restore: the record's flag lives for the whole mode.
    fixture.state.borrow_mut().events.clear();
    let second = apply_maximize_layout(
        crate::layout::MaximizeLayoutContext {
            window_ids: &[id],
            target: id,
            target_was_proxy: true,
            screen_bounds: screen,
            config: &fixture.tree.config,
            desktop: &fixture.desktop,
            writer: &fixture.writer,
            diagnostics: &fixture.diagnostics,
            parked_return_frames: &mut parked_return_frames,
        },
        &mut memory,
        &mut fixture.standins,
    );
    assert_eq!(
        second.writes, 0,
        "an already restored target is not rewritten"
    );
    assert!(fixture.standins.reveals.borrow().is_empty());
    assert_eq!(
        second
            .window_results
            .first()
            .map(|result| result.status.clone()),
        Some(LayoutWindowStatus::Skipped(
            LayoutWindowReason::AlreadyAtTarget
        ))
    );
}

#[test]
fn maximize_entry_hands_a_refused_restore_to_the_cover_flight_endpoint() {
    let id = LogicalWindowId(5_400_706);
    let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
    let mut fixture = fixture(id, WindowLimits::unconstrained());
    fixture.screen = screen;
    fixture.tree = crate::ContainerTree::new(crate::LayoutConfig {
        layout_transition_animation: true,
        layout_transition_duration_ms: 300,
        ..crate::LayoutConfig::default()
    });
    fixture.state.borrow_mut().rejected_window = Some(id);
    let offscreen_rect = crate::layout::calculate_offscreen_rect(
        crate::Size::new(640.0, 480.0),
        screen,
        crate::OffscreenCorner::BottomRight,
    );
    let mut memory = LayoutMemory::default();
    memory.record_applied(
        id,
        LayoutEffect::SnapshotProxy {
            proxy_rect: Rect::new(500.0, 400.0, 640.0, 480.0),
            offscreen_rect,
            target_aspect_ratio: 4.0 / 3.0,
            best_capture_size: crate::Size::new(640.0, 480.0),
        },
    );
    let mut parked_return_frames = BTreeMap::new();

    let report = apply_maximize_layout(
        crate::layout::MaximizeLayoutContext {
            window_ids: &[id],
            target: id,
            target_was_proxy: true,
            screen_bounds: screen,
            config: &fixture.tree.config,
            desktop: &fixture.desktop,
            writer: &fixture.writer,
            diagnostics: &fixture.diagnostics,
            parked_return_frames: &mut parked_return_frames,
        },
        &mut memory,
        &mut fixture.standins,
    );

    // Item #167: the pass writes nothing for a covered target, so a refusal is
    // the endpoint landing's outcome, not this pass's. The pass hands the
    // flight over and the refusal keeps the cover up (fail closed, ADR-0032).
    assert_eq!(report.errors, 0, "the pass itself wrote nothing to refuse");
    assert!(
        report.standin_dismissals.is_empty(),
        "the cover is not handed on before the endpoint"
    );
    assert_eq!(report.standin_cover_flights.len(), 1);
    assert_eq!(
        memory.last_applied.get(&id),
        Some(&LayoutEffect::PlaceRealWindow(maximize_rect(
            screen,
            &fixture.tree.config
        ))),
        "the record hands the placement to the endpoint write"
    );
}

/// The Monocle-entry case the ticket names (Item #167): the cover, not the
/// real window, carries the enlarge. The pass hands one cover flight from the
/// cover's proxy rect to the Maximize target; the real window's own transition
/// stays `Instant` and is written at the flight's endpoint.
#[test]
fn maximize_entry_enlarges_the_cover_and_keeps_the_real_write_instant() {
    let id = LogicalWindowId(5_400_710);
    let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
    let mut fixture = fixture(id, WindowLimits::unconstrained());
    fixture.screen = screen;
    fixture.tree = crate::ContainerTree::new(crate::LayoutConfig {
        layout_transition_animation: true,
        layout_transition_duration_ms: 300,
        ..crate::LayoutConfig::default()
    });
    let proxy_rect = Rect::new(200.0, 200.0, 640.0, 480.0);
    let offscreen_rect = crate::layout::calculate_offscreen_rect(
        crate::Size::new(640.0, 480.0),
        screen,
        crate::OffscreenCorner::BottomRight,
    );
    set_live_frame(&fixture, id, offscreen_rect);
    let mut memory = LayoutMemory::default();
    memory.record_applied(
        id,
        LayoutEffect::SnapshotProxy {
            proxy_rect,
            offscreen_rect,
            target_aspect_ratio: 4.0 / 3.0,
            best_capture_size: crate::Size::new(640.0, 480.0),
        },
    );
    fixture.state.borrow_mut().events.clear();
    let mut parked_return_frames = BTreeMap::new();

    let report = apply_maximize_layout(
        crate::layout::MaximizeLayoutContext {
            window_ids: &[id],
            target: id,
            target_was_proxy: true,
            screen_bounds: screen,
            config: &fixture.tree.config,
            desktop: &fixture.desktop,
            writer: &fixture.writer,
            diagnostics: &fixture.diagnostics,
            parked_return_frames: &mut parked_return_frames,
        },
        &mut memory,
        &mut fixture.standins,
    );

    let expected = maximize_rect(screen, &fixture.tree.config);
    assert_eq!(
        report.standin_cover_flights.as_slice(),
        [crate::StandInCoverFlight {
            window_id: id,
            from: proxy_rect,
            to: expected,
            intent: crate::FlightIntent::Land,
        }],
        "the cover flies the enlarge on the engine timeline"
    );
    let result = report.window_results.first().expect("the target reported");
    assert_eq!(
        result.transition.kind,
        TransitionKind::Instant,
        "the real window's own write stays the endpoint's instant hand-over"
    );
    assert_eq!(result.transition.from, Some(offscreen_rect));
    assert_eq!(result.transition.to, expected);
    let events = fixture.state.borrow().events.clone();
    assert!(
        !events
            .iter()
            .any(|event| event.starts_with("animated-write:")),
        "the real window never animates its own enlarge: {events:?}"
    );
    assert_eq!(fixture.state.borrow().animated_writes.len(), 0);
    assert_eq!(
        report.writes, 0,
        "the pass books no write: the cover flight's endpoint owns it"
    );
    assert_eq!(
        fixture.state.borrow().windows[&id].frame,
        Some(offscreen_rect),
        "the real window stays parked offscreen until the endpoint"
    );
}

/// The same entry pass that hands the target's enlarge to its cover parks every
/// other window instantly: the park legs race no visible frame, so the visible
/// motion is only the target's cover flight.
#[test]
fn maximize_entry_parks_the_other_windows_instantly_while_the_cover_enlarges() {
    let target = LogicalWindowId(5_400_720);
    let neighbour = LogicalWindowId(5_400_721);
    let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
    let mut fixture = crate::layout::tests::support::fixture_for(
        &[target, neighbour],
        WindowLimits::unconstrained(),
    );
    fixture.screen = screen;
    fixture.tree = crate::ContainerTree::new(crate::LayoutConfig {
        layout_transition_animation: true,
        layout_transition_duration_ms: 300,
        ..crate::LayoutConfig::default()
    });
    let proxy_rect = Rect::new(200.0, 200.0, 640.0, 480.0);
    let neighbour_rect = Rect::new(500.0, 100.0, 480.0, 300.0);
    let offscreen_rect = crate::layout::calculate_offscreen_rect(
        crate::Size::new(640.0, 480.0),
        screen,
        crate::OffscreenCorner::BottomRight,
    );
    {
        let mut state = fixture.state.borrow_mut();
        let live = state.windows.get_mut(&target).expect("the target window");
        live.frame = Some(proxy_rect);
        live.window.cg_bounds = Some(proxy_rect);
        let live = state.windows.get_mut(&neighbour).expect("the neighbour");
        live.frame = Some(neighbour_rect);
        live.window.cg_bounds = Some(neighbour_rect);
    }
    let mut memory = LayoutMemory::default();
    memory.record_applied(
        target,
        LayoutEffect::SnapshotProxy {
            proxy_rect,
            offscreen_rect,
            target_aspect_ratio: 4.0 / 3.0,
            best_capture_size: crate::Size::new(640.0, 480.0),
        },
    );
    memory.record_applied(neighbour, LayoutEffect::PlaceRealWindow(neighbour_rect));
    fixture.state.borrow_mut().events.clear();
    let mut parked_return_frames = BTreeMap::new();

    let report = apply_maximize_layout(
        crate::layout::MaximizeLayoutContext {
            window_ids: &[target, neighbour],
            target,
            target_was_proxy: true,
            screen_bounds: screen,
            config: &fixture.tree.config,
            desktop: &fixture.desktop,
            writer: &fixture.writer,
            diagnostics: &fixture.diagnostics,
            parked_return_frames: &mut parked_return_frames,
        },
        &mut memory,
        &mut fixture.standins,
    );

    let neighbour_result = report
        .window_results
        .iter()
        .find(|result| result.window_id == neighbour)
        .expect("the neighbour reported");
    assert_eq!(
        neighbour_result.transition.kind,
        TransitionKind::Instant,
        "a park leg is never animated (ADR-0044 §1)"
    );
    assert!(
        neighbour_result
            .transition
            .from
            .is_none_or(|from| crate::frame_is_visible(from, &[screen]),),
        "the park only moved the window off screen"
    );
    let events = fixture.state.borrow().events.clone();
    assert!(
        events
            .iter()
            .any(|event| event == &format!("write:{}", neighbour.0)),
        "the neighbour parked through the instant port: {events:?}"
    );
    assert!(
        !events
            .iter()
            .any(|event| event == &format!("animated-write:{}", neighbour.0)),
        "the neighbour never animates: {events:?}"
    );
    assert!(
        !events
            .iter()
            .any(|event| event == &format!("animated-write:{}", target.0)),
        "the real target never animates: its cover carries the enlarge: {events:?}"
    );
    assert_eq!(
        report
            .standin_cover_flights
            .iter()
            .find(|flight| flight.window_id == target)
            .copied(),
        Some(crate::StandInCoverFlight {
            window_id: target,
            from: proxy_rect,
            to: maximize_target_rect(
                screen,
                fixture.tree.config.space_padding,
                fixture.tree.config.container_padding
            ),
            intent: crate::FlightIntent::Land,
        }),
        "the target's cover flies to the Maximize frame"
    );
    let sibling_flight = report
        .standin_cover_flights
        .iter()
        .find(|flight| flight.window_id == neighbour)
        .expect("the visible neighbour pushes out offscreen in the same pass");
    assert_eq!(sibling_flight.intent, crate::FlightIntent::DismissParked);
    assert!(!crate::frame_is_visible(sibling_flight.to, &[screen]));
    let target_result = report
        .window_results
        .iter()
        .find(|result| result.window_id == target)
        .expect("the target reported");
    assert_eq!(target_result.transition.kind, TransitionKind::Instant);
}

/// Item #167 (exit): the target currently presented by a cover keeps its
/// visible motion on the cover. The cover flies from the Maximize frame to the
/// restored container frame and the endpoint writes the real window there, so
/// the exit never teleports the cover.
#[test]
fn maximize_exit_flies_a_covered_targets_cover_to_its_restored_frame() {
    let id = LogicalWindowId(5_400_740);
    let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
    let mut fixture = fixture(id, WindowLimits::unconstrained());
    fixture.screen = screen;
    fixture.tree = crate::ContainerTree::new(crate::LayoutConfig {
        layout_transition_animation: true,
        layout_transition_duration_ms: 300,
        ..crate::LayoutConfig::default()
    });
    let maximized = maximize_rect(screen, &fixture.tree.config);
    let target_return = Rect::new(100.0, 100.0, 640.0, 480.0);
    let offscreen_rect = crate::layout::calculate_offscreen_rect(
        maximized.size,
        screen,
        crate::OffscreenCorner::BottomRight,
    );
    let mut memory = LayoutMemory::default();
    memory.record_applied(
        id,
        LayoutEffect::SnapshotProxy {
            proxy_rect: maximized,
            offscreen_rect,
            target_aspect_ratio: 4.0 / 3.0,
            best_capture_size: maximized.size,
        },
    );
    fixture.state.borrow_mut().events.clear();

    let placements = [crate::layout::MaximizeExitPlacement {
        window_id: id,
        state: crate::WindowTileState::Normal {
            frame: target_return,
        },
    }];
    let config = fixture.tree.config.clone();
    let report = crate::layout::apply_maximize_exit_placements(
        id,
        &placements,
        screen,
        &config,
        &fixture.writer,
        &fixture.diagnostics,
        &mut fixture.standins,
        &mut memory,
    );

    assert_eq!(
        report.standin_cover_flights.as_slice(),
        [crate::StandInCoverFlight {
            window_id: id,
            from: maximized,
            to: target_return,
            intent: crate::FlightIntent::Land,
        }],
        "the cover carries the restore and lands on the container frame"
    );
    assert_eq!(
        report.writes, 0,
        "the pass writes nothing visible: the cover's endpoint owns the write"
    );
    assert!(
        fixture
            .state
            .borrow()
            .events
            .iter()
            .all(|event| !event.starts_with("animated-write:")),
        "the real window never animates its own restore: the cover flies"
    );
    assert_eq!(
        memory.last_applied.get(&id),
        Some(&LayoutEffect::PlaceRealWindow(target_return)),
        "the placement is recorded for the endpoint landing"
    );
    assert!(!memory.parks_real_window(id));
}

/// The shared Item #170 fixture: the animated screen, the Maximize frame, and
/// the cover the Monocle entry left on screen (its own registration forgotten
/// so the exit's capture is what the test sees).
fn exit_capture_fixture(id: LogicalWindowId) -> (Fixture, Rect) {
    let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
    let mut fixture = fixture(id, WindowLimits::unconstrained());
    fixture.screen = screen;
    fixture.tree = crate::ContainerTree::new(crate::LayoutConfig {
        layout_transition_animation: true,
        layout_transition_duration_ms: 300,
        ..crate::LayoutConfig::default()
    });
    let maximized = maximize_rect(screen, &fixture.tree.config);
    fixture
        .standins
        .present(id, maximized, StandInContent::Snapshot(None));
    fixture.standins.snapshot_registrations.borrow_mut().clear();
    (fixture, maximized)
}

fn exit_placements_report(
    fixture: &mut Fixture,
    memory: &mut LayoutMemory,
    state: crate::WindowTileState,
) -> crate::layout::LayoutPassReport {
    let id = crate::LogicalWindowId(5_400_743);
    let placements = [crate::layout::MaximizeExitPlacement {
        window_id: id,
        state,
    }];
    let config = fixture.tree.config.clone();
    crate::layout::apply_maximize_exit_placements(
        id,
        &placements,
        fixture.screen,
        &config,
        &fixture.writer,
        &fixture.diagnostics,
        &mut fixture.standins,
        memory,
    )
}

/// Item #170 (H1): a fitting restore has no capture target of its own, so a
/// cover the Monocle entry left on screen must still register one — otherwise
/// it keeps showing the stale cached frame or blank glass for the whole flight.
#[test]
fn maximize_exit_registers_a_capture_for_a_cover_it_inherits() {
    let id = LogicalWindowId(5_400_743);
    let (mut fixture, maximized) = exit_capture_fixture(id);
    let offscreen_rect = crate::layout::calculate_offscreen_rect(
        maximized.size,
        fixture.screen,
        crate::OffscreenCorner::BottomRight,
    );
    let mut memory = LayoutMemory::default();
    memory.record_applied(
        id,
        LayoutEffect::SnapshotProxy {
            proxy_rect: maximized,
            offscreen_rect,
            target_aspect_ratio: 4.0 / 3.0,
            best_capture_size: maximized.size,
        },
    );
    let target_return = Rect::new(100.0, 100.0, 640.0, 480.0);
    let report = exit_placements_report(
        &mut fixture,
        &mut memory,
        crate::WindowTileState::Normal {
            frame: target_return,
        },
    );

    assert_eq!(
        report.standin_cover_flights.as_slice(),
        [crate::StandInCoverFlight {
            window_id: id,
            from: maximized,
            to: target_return,
            intent: crate::FlightIntent::Land,
        }],
        "the inherited cover carries the restore"
    );
    let face_target = crate::SnapshotTarget {
        target_aspect_ratio: maximized.size.width / maximized.size.height,
        best_capture_size: maximized.size,
    };
    assert_eq!(
        fixture.standins.snapshot_registrations.borrow().as_slice(),
        &[(id, face_target)],
        "the cover is registered for one capture at its live face"
    );
}

/// Item #170 (H1): a proxy exit whose cover is already on screen registers a
/// fresh capture at the proxy's planned geometry without re-presenting it.
#[test]
fn maximize_exit_registers_a_capture_for_a_proxy_cover_already_on_screen() {
    let id = LogicalWindowId(5_400_743);
    let (mut fixture, maximized) = exit_capture_fixture(id);
    let proxy_rect = Rect::new(100.0, 100.0, 640.0, 480.0);
    let offscreen_rect = crate::layout::calculate_offscreen_rect(
        proxy_rect.size,
        fixture.screen,
        crate::OffscreenCorner::BottomRight,
    );
    let mut memory = LayoutMemory::default();
    memory.record_applied(id, LayoutEffect::PlaceRealWindow(maximized));
    let report = exit_placements_report(
        &mut fixture,
        &mut memory,
        crate::WindowTileState::SnapshotProxy {
            proxy_rect,
            offscreen_rect,
            target_aspect_ratio: 4.0 / 3.0,
            best_capture_size: proxy_rect.size,
        },
    );

    assert_eq!(
        report.standin_cover_flights.as_slice(),
        [crate::StandInCoverFlight {
            window_id: id,
            from: maximized,
            to: proxy_rect,
            intent: crate::FlightIntent::Resident,
        }],
        "the resident cover flies to the proxy rect and stays"
    );
    let proxy_target = crate::SnapshotTarget {
        target_aspect_ratio: 4.0 / 3.0,
        best_capture_size: proxy_rect.size,
    };
    assert_eq!(
        fixture.standins.snapshot_registrations.borrow().as_slice(),
        &[(id, proxy_target)],
        "the resident cover is re-registered at the proxy's geometry"
    );
    assert_eq!(
        fixture
            .standins
            .presentations
            .borrow()
            .iter()
            .filter(|(stand_in, _, _)| *stand_in == id)
            .count(),
        1,
        "the cover stays where it is instead of being presented again"
    );
}

/// Item #167 (exit) rule 1: a real window whose restored frame fits flies
/// itself, with the ordinary animated write and no cover involved.
#[test]
fn maximize_exit_animates_the_real_window_when_the_restored_frame_fits() {
    let id = LogicalWindowId(5_400_741);
    let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
    let mut fixture = fixture(id, WindowLimits::unconstrained());
    fixture.screen = screen;
    fixture.tree = crate::ContainerTree::new(crate::LayoutConfig {
        layout_transition_animation: true,
        layout_transition_duration_ms: 300,
        ..crate::LayoutConfig::default()
    });
    let maximized = maximize_rect(screen, &fixture.tree.config);
    let target_return = Rect::new(100.0, 100.0, 640.0, 480.0);
    let mut memory = LayoutMemory::default();
    memory.record_applied(id, LayoutEffect::PlaceRealWindow(maximized));
    fixture.state.borrow_mut().events.clear();

    let placements = [crate::layout::MaximizeExitPlacement {
        window_id: id,
        state: crate::WindowTileState::Normal {
            frame: target_return,
        },
    }];
    let config = fixture.tree.config.clone();
    let report = crate::layout::apply_maximize_exit_placements(
        id,
        &placements,
        screen,
        &config,
        &fixture.writer,
        &fixture.diagnostics,
        &mut fixture.standins,
        &mut memory,
    );
    assert_eq!(
        report.standin_cover_flights.len(),
        1,
        "a visible real target flies a Transition cover after Item #196 ticket 03"
    );
    assert_eq!(report.standin_cover_flights[0].from, maximized);
    assert_eq!(report.standin_cover_flights[0].to, target_return);
    assert_eq!(
        report.standin_cover_flights[0].intent,
        crate::FlightIntent::Land
    );
    let result = report.window_results.first().expect("the target reported");
    assert_eq!(result.transition.from, Some(maximized));
    assert_eq!(result.transition.to, target_return);
    let events = fixture.state.borrow().events.clone();
    assert!(
        events
            .iter()
            .any(|event| event == &format!("standin:present:{}", id.0)),
        "the Transition cover presents at the live face: {events:?}"
    );
    assert!(
        events
            .iter()
            .any(|event| event == &format!("write:{}", id.0)),
        "the real window parks behind its cover: {events:?}"
    );
    assert!(
        events
            .iter()
            .all(|event| !event.starts_with("animated-write:")),
        "no real-window per-frame animation exists: {events:?}"
    );
}
/// Item #167 (exit) rule 2's second clause: when the restored frame cannot
/// hold the window, the cover substitutes the real window first, then flies to
/// the proxy rect and stays there. The real window parks behind it instantly.
#[test]
fn maximize_exit_substitutes_a_cover_when_the_restored_frame_cannot_hold_the_window() {
    let id = LogicalWindowId(5_400_742);
    let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
    let mut fixture = fixture(id, WindowLimits::unconstrained());
    fixture.screen = screen;
    fixture.tree = crate::ContainerTree::new(crate::LayoutConfig {
        layout_transition_animation: true,
        layout_transition_duration_ms: 300,
        ..crate::LayoutConfig::default()
    });
    let maximized = maximize_rect(screen, &fixture.tree.config);
    let proxy_rect = Rect::new(100.0, 100.0, 640.0, 480.0);
    let offscreen_rect = crate::layout::calculate_offscreen_rect(
        proxy_rect.size,
        screen,
        crate::OffscreenCorner::BottomRight,
    );
    let mut memory = LayoutMemory::default();
    memory.record_applied(id, LayoutEffect::PlaceRealWindow(maximized));
    fixture.state.borrow_mut().events.clear();

    let placements = [crate::layout::MaximizeExitPlacement {
        window_id: id,
        state: crate::WindowTileState::SnapshotProxy {
            proxy_rect,
            offscreen_rect,
            target_aspect_ratio: 4.0 / 3.0,
            best_capture_size: proxy_rect.size,
        },
    }];
    let config = fixture.tree.config.clone();
    let report = crate::layout::apply_maximize_exit_placements(
        id,
        &placements,
        screen,
        &config,
        &fixture.writer,
        &fixture.diagnostics,
        &mut fixture.standins,
        &mut memory,
    );

    assert_eq!(
        report.standin_cover_flights.as_slice(),
        [crate::StandInCoverFlight {
            window_id: id,
            from: maximized,
            to: proxy_rect,
            intent: crate::FlightIntent::Resident,
        }],
        "the cover substitutes the real window at its live frame, then flies"
    );
    let presentations = fixture.standins.presentations.borrow();
    assert_eq!(
        presentations
            .first()
            .map(|(window_id, rect, _)| (*window_id, *rect)),
        Some((id, maximized)),
        "the cover appears exactly where the real window is, so nothing jumps"
    );
    assert!(
        fixture
            .state
            .borrow()
            .events
            .iter()
            .any(|event| event == &format!("write:{}", id.0)),
        "the real window parks behind the cover instantly"
    );
    assert_eq!(report.writes, 1, "the park is the pass's only write");
    assert!(
        memory.parks_real_window(id),
        "the cover stays as the resident proxy"
    );
}

/// Item #164: the exit's restore of a window the Maximize entry parked is the
/// unpark arm first — move it off the visible area at the landing size, then
/// place it — so the resize happens where the user cannot see it.
#[test]
fn maximize_exit_moves_a_parked_neighbour_off_screen_before_resizing_it() {
    let target = LogicalWindowId(5_400_801);
    let neighbour = LogicalWindowId(5_400_802);
    let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
    let mut fixture =
        super::support::fixture_for(&[target, neighbour], WindowLimits::unconstrained());
    fixture.screen = screen;
    let config = fixture.tree.config.clone();
    let maximized = Rect::new(0.0, 25.0, 1000.0, 750.0);
    let target_return = Rect::new(100.0, 100.0, 400.0, 300.0);
    let neighbour_return = Rect::new(500.0, 400.0, 640.0, 480.0);
    let mut memory = LayoutMemory::default();
    memory.record_applied(target, LayoutEffect::PlaceRealWindow(maximized));
    memory.record_applied(
        neighbour,
        LayoutEffect::ParkedRealWindow {
            offscreen_rect: crate::layout::calculate_offscreen_rect(
                crate::Size::new(640.0, 480.0),
                screen,
                config.offscreen_corner,
            ),
        },
    );
    fixture.state.borrow_mut().intents.clear();

    let placements = [
        MaximizeExitPlacement {
            window_id: target,
            state: crate::WindowTileState::Normal {
                frame: target_return,
            },
        },
        MaximizeExitPlacement {
            window_id: neighbour,
            state: crate::WindowTileState::Normal {
                frame: neighbour_return,
            },
        },
    ];
    crate::layout::apply_maximize_exit_placements(
        target,
        &placements,
        screen,
        &config,
        &fixture.writer,
        &fixture.diagnostics,
        &mut fixture.standins,
        &mut memory,
    );

    let state = fixture.state.borrow();
    let legs: Vec<&crate::WriteIntent> = state
        .intents
        .iter()
        .filter(|(window, _)| *window == neighbour)
        .map(|(_, intent)| intent)
        .collect();
    assert_eq!(legs.len(), 2, "an unpark is two legs: park, then place");
    assert!(
        matches!(legs[0].kind, crate::WriteKind::Park { .. }),
        "the first leg is the park that moves the window out"
    );
    assert_eq!(
        legs[0].frame,
        crate::layout::calculate_offscreen_rect(
            neighbour_return.size,
            screen,
            config.offscreen_corner,
        ),
        "the park anchors at the landing size"
    );
    assert!(
        !crate::frame_is_visible(legs[0].frame, &[screen]),
        "the park rect is off screen, so the resize it precedes is invisible"
    );
    assert_eq!(legs[1].frame, neighbour_return);
    assert_eq!(
        legs[1].kind,
        crate::WriteKind::Unpark { interactive: false },
        "the unpack landing is an explicit unpark, not an ordinary place"
    );
}
