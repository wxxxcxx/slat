//! Restoring a Maximize target that entered its mode behind a stand-in or
//! parked offscreen.

use super::support::fixture;
use crate::layout::{
    LayoutEffect, LayoutMemory, LayoutWindowReason, LayoutWindowStatus, TransitionKind,
    apply_maximize_layout, maximize_target_rect,
};
use crate::{Rect, WindowId, WindowLimits};
use std::collections::BTreeMap;

#[test]
fn maximize_entry_restores_a_proxy_target_and_hands_its_cover_to_the_landing_check() {
    let id = WindowId(5_400_703);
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

    let expected = maximize_target_rect(screen, fixture.tree.config.space_padding.largest_inset());
    // Item #167: the covered target's visible face is its cover, so the pass
    // hands the enlarge to a cover flight instead of writing the real window.
    // Writing it here would expose it past the still-small cover.
    assert_eq!(
        fixture.state.borrow().windows[&id].frame,
        Some(Rect::new(500.0, 400.0, 640.0, 480.0)),
        "the real window never moves while its cover flies"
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
        }],
        "the cover flies from its proxy rect to the Maximize target"
    );
    assert_eq!(
        fixture.state.borrow().events,
        vec!["read:limits:5400703".to_string()],
        "the pass reads the limits and writes nothing"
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
    let id = WindowId(5_400_704);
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

    let expected = maximize_target_rect(screen, fixture.tree.config.space_padding.largest_inset());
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
    let id = WindowId(5_400_705);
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
    let expected = maximize_target_rect(screen, fixture.tree.config.space_padding.largest_inset());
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
    let id = WindowId(5_400_706);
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
        Some(&LayoutEffect::PlaceRealWindow(maximize_target_rect(
            screen,
            fixture.tree.config.space_padding.largest_inset()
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
    let id = WindowId(5_400_710);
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
    {
        let mut state = fixture.state.borrow_mut();
        let live = state.windows.get_mut(&id).expect("the target window");
        live.frame = Some(proxy_rect);
        live.window.cg_bounds = Some(proxy_rect);
    }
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

    let expected = maximize_target_rect(screen, fixture.tree.config.space_padding.largest_inset());
    assert_eq!(
        report.standin_cover_flights.as_slice(),
        [crate::StandInCoverFlight {
            window_id: id,
            from: proxy_rect,
            to: expected,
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
        Some(proxy_rect),
        "the real window keeps its cover's frame until the endpoint"
    );
}

/// The same entry pass that hands the target's enlarge to its cover parks every
/// other window instantly: the park legs race no visible frame, so the visible
/// motion is only the target's cover flight.
#[test]
fn maximize_entry_parks_the_other_windows_instantly_while_the_cover_enlarges() {
    let target = WindowId(5_400_720);
    let neighbour = WindowId(5_400_721);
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
        report.standin_cover_flights.as_slice(),
        [crate::StandInCoverFlight {
            window_id: target,
            from: proxy_rect,
            to: maximize_target_rect(screen, fixture.tree.config.space_padding.largest_inset()),
        }],
        "the target's cover flies to the Maximize frame"
    );
    let target_result = report
        .window_results
        .iter()
        .find(|result| result.window_id == target)
        .expect("the target reported");
    assert_eq!(target_result.transition.kind, TransitionKind::Instant);
}
