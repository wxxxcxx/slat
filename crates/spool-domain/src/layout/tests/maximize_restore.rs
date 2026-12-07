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
    assert_eq!(fixture.state.borrow().windows[&id].frame, Some(expected));
    // Restore, then enlarge: the real frame is raised onto the cover's visible
    // face first, and only then does the Maximize frame get written. The cover
    // itself stays for one frame — the same landing check every dismissed
    // Maximize cover goes through — so the pass reports the dismissal instead
    // of dropping the cover from here.
    assert_eq!(fixture.standins.reveals.borrow().as_slice(), [id]);
    assert!(
        fixture.standins.dismissals.borrow().is_empty(),
        "the cover lands from the engine loop's live-fact check"
    );
    assert_eq!(report.standin_dismissals.as_slice(), [id]);
    assert_eq!(
        fixture.state.borrow().events,
        vec![
            "read:limits:5400703".to_string(),
            format!("standin:reveal:{}", id.0),
            format!("write:{}", id.0),
            format!("write:{}", id.0),
        ],
        "reveal precedes the lift write, and the lift precedes the enlarge"
    );
    // Two writes for the target: the instant lift onto the cover's face, then
    // the enlarge leg. With the animation switches off (this fixture) both
    // are instant; the animated fixture below pins the enlarge intent.
    assert_eq!(report.writes, 2, "lift and enlarge are two writes");
    let lift = report.window_results.first().expect("the lift reported");
    assert_eq!(lift.window_id, id);
    assert_eq!(lift.transition.kind, TransitionKind::Instant);
    assert_eq!(
        lift.transition.to,
        Rect::new(500.0, 400.0, 640.0, 480.0),
        "the lift places the real window on the cover's proxy rect"
    );
    assert_eq!(
        lift.status.clone(),
        LayoutWindowStatus::Written(LayoutWindowReason::TargetChanged)
    );
    let enlarge = report.window_results.get(1).expect("the enlarge reported");
    assert_eq!(enlarge.window_id, id);
    assert_eq!(enlarge.transition.from, Some(lift.transition.to));
    assert_eq!(enlarge.transition.to, expected);
    assert_eq!(
        enlarge.status.clone(),
        LayoutWindowStatus::Written(LayoutWindowReason::TargetChanged)
    );
    assert!(!memory.parks_real_window(id));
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
    assert_eq!(fixture.standins.reveals.borrow().as_slice(), [id]);
    assert_eq!(first.standin_dismissals.as_slice(), [id]);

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
    assert_eq!(fixture.standins.reveals.borrow().as_slice(), [id]);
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
fn maximize_entry_keeps_the_cover_when_the_restore_write_is_refused() {
    let id = WindowId(5_400_706);
    let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
    let mut fixture = fixture(id, WindowLimits::unconstrained());
    fixture.screen = screen;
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

    // A refused restore is diagnosed and the cover stays up: the real window
    // never moved, so nothing may be revealed in its place (fail closed).
    assert_eq!(report.errors, 1);
    assert_eq!(
        report
            .window_results
            .first()
            .map(|result| result.status.clone()),
        Some(LayoutWindowStatus::Rejected {
            reason: LayoutWindowReason::WriteRefused,
            error: "synthetic refusal".to_string(),
        })
    );
    assert!(
        report.standin_dismissals.is_empty(),
        "the cover is not handed on"
    );
    assert!(memory.parks_real_window(id), "the window is still parked");
}

/// The Monocle-entry case the ticket names: a target presented by a stand-in
/// is enlarged with an animation, and the lift that reveals it stays instant.
/// The two writes are separate report entries, so the daemon's frame timeline
/// starts from the visible face the lift produced.
#[test]
fn maximize_entry_animates_the_enlarge_after_an_instant_lift() {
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
    let lift = report.window_results.first().expect("the lift reported");
    assert_eq!(
        lift.transition.kind,
        TransitionKind::Instant,
        "the lift that ends the park is instant (ADR-0044 §5)"
    );
    let enlarge = report.window_results.get(1).expect("the enlarge reported");
    assert_eq!(
        enlarge.transition.kind,
        TransitionKind::Animated,
        "the enlarge starts from the visible face the lift produced"
    );
    assert_eq!(enlarge.transition.from, Some(proxy_rect));
    assert_eq!(enlarge.transition.to, expected);
    let events = fixture.state.borrow().events.clone();
    assert_eq!(
        events
            .iter()
            .filter(|event| event.starts_with("animated-write:"))
            .cloned()
            .collect::<Vec<_>>(),
        vec![format!("animated-write:{}", id.0)],
        "exactly one animated write: the enlarge: {events:?}"
    );
    assert_eq!(fixture.state.borrow().animated_writes.len(), 1);
    assert_eq!(
        report.writes, 2,
        "lift and enlarge, never one collapsed write"
    );
}

/// The same entry pass that animates the target's enlarge parks every other
/// window instantly: the park legs race no visible frame, so the visible
/// motion is only the target's own timeline.
#[test]
fn maximize_entry_parks_the_other_windows_instantly_while_the_target_enlarges() {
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
        events
            .iter()
            .any(|event| event == &format!("animated-write:{}", target.0)),
        "the target's enlarge is the pass's animation: {events:?}"
    );
    let target_results: Vec<_> = report
        .window_results
        .iter()
        .filter(|result| result.window_id == target)
        .collect();
    assert_eq!(target_results.len(), 2, "lift and enlarge");
    assert_eq!(target_results[0].transition.kind, TransitionKind::Instant);
    assert_eq!(target_results[1].transition.kind, TransitionKind::Animated);
}
