use super::support::{fixture, fixture_for};
use crate::layout::{
    LayoutEffect, LayoutMemory, LayoutWindowReason, LayoutWindowStatus, MaximizeExitPlacement,
    TransitionKind, WindowTileState, apply_maximize_exit_placements, apply_maximize_layout,
    maximize_target_rect,
};
use crate::{ContainerTree, LayoutConfig, LayoutPadding, LogicalWindowId, Rect, WindowLimits};
use std::collections::BTreeMap;

const MAXIMIZE_ANIMATED_IDS: [LogicalWindowId; 2] =
    [LogicalWindowId(5_400_001), LogicalWindowId(5_400_002)];

/// A two-window Maximize fixture with the tween switches on (the defaults) and
/// the target already sitting fully on the display, so the animated policy can
/// select its `Animated` leg. `ring` is the Space padding inset.
fn animated_maximize_fixture(
    ids: &[LogicalWindowId; 2],
    ring: f64,
    target_from: Rect,
) -> (
    super::support::Fixture,
    Rect,
    LayoutMemory,
    BTreeMap<LogicalWindowId, Rect>,
) {
    let mut fixture = fixture_for(ids, WindowLimits::unconstrained());
    fixture.tree = ContainerTree::new(LayoutConfig {
        space_padding: LayoutPadding {
            top: ring,
            bottom: ring,
            left: ring,
            right: ring,
        },
        offscreen_corner: crate::OffscreenCorner::BottomRight,
        ..LayoutConfig::default()
    });
    fixture.tree.insert_dwindle(ids, fixture.screen);
    let screen = Rect::new(0.0, 25.0, 1000.0, 750.0);
    fixture.screen = screen;
    if let Some(live) = fixture.state.borrow_mut().windows.get_mut(&ids[0]) {
        live.frame = Some(target_from);
        live.window.cg_bounds = Some(target_from);
    }
    fixture.state.borrow_mut().events.clear();
    // Maximize animates only a leg it can prove: the target's `from` frame is
    // the last geometry this daemon applied, exactly as a settled pass reads
    // it. The caller seeds that memory, mirroring a window on screen before
    // the hotkey.
    let mut memory = LayoutMemory::default();
    memory.record_applied(ids[0], LayoutEffect::PlaceRealWindow(target_from));
    // A neighbour's remembered effect is its offscreen park, the one Maximize
    // entry wrote. Seeding it keeps every consumer honest about the case the
    // instant-park contract exists for: an unpark is a leg across the display
    // edge, so it can never tween.
    memory.record_applied(
        ids[1],
        LayoutEffect::ParkedRealWindow {
            offscreen_rect: crate::layout::calculate_offscreen_rect(
                crate::Size::new(640.0, 480.0),
                screen,
                crate::OffscreenCorner::BottomRight,
            ),
        },
    );
    (fixture, screen, memory, BTreeMap::new())
}

#[test]
fn maximize_target_rect_insets_all_four_sides_without_negative_sizes() {
    let uniform = LayoutPadding {
        top: 6.0,
        bottom: 6.0,
        left: 6.0,
        right: 6.0,
    };
    // A primary display: 1920x1080 inset by the padding ring plus the
    // single-window container padding.
    assert_eq!(
        maximize_target_rect(Rect::new(0.0, 0.0, 1920.0, 1080.0), uniform, 6.0),
        Rect::new(12.0, 12.0, 1896.0, 1056.0)
    );
    // A secondary display left of and above the main one keeps its negative
    // origin; every side still moves inward.
    assert_eq!(
        maximize_target_rect(Rect::new(-1920.0, -200.0, 1920.0, 1080.0), uniform, 6.0),
        Rect::new(-1908.0, -188.0, 1896.0, 1056.0)
    );
    // Zero padding reproduces the full-visible-frame target.
    let visible = Rect::new(0.0, 25.0, 1000.0, 750.0);
    let none = LayoutPadding {
        top: 0.0,
        bottom: 0.0,
        left: 0.0,
        right: 0.0,
    };
    assert_eq!(maximize_target_rect(visible, none, 0.0), visible);
    // A display narrower than the padding clamps each inset to zero size
    // instead of producing a negative width or height.
    assert_eq!(
        maximize_target_rect(Rect::new(10.0, 20.0, 8.0, 4.0), uniform, 6.0),
        Rect::new(22.0, 32.0, 0.0, 0.0)
    );
    // Padding larger than the display collapses per axis, never negative.
    assert_eq!(
        maximize_target_rect(
            Rect::new(0.0, 0.0, 100.0, 80.0),
            LayoutPadding {
                top: 1000.0,
                bottom: 1000.0,
                left: 1000.0,
                right: 1000.0,
            },
            6.0,
        ),
        Rect::new(1006.0, 1006.0, 0.0, 0.0)
    );
}

#[test]
fn maximize_target_rect_equals_single_window_tiling_for_symmetric_and_asymmetric_space_padding() {
    let screen = Rect::new(-100.0, 25.0, 1440.0, 900.0);
    for (space_padding, container_padding) in [
        (
            LayoutPadding {
                top: 6.0,
                bottom: 6.0,
                left: 6.0,
                right: 6.0,
            },
            6.0,
        ),
        (
            LayoutPadding {
                top: 4.0,
                bottom: 14.0,
                left: 2.0,
                right: 18.0,
            },
            6.0,
        ),
        (
            LayoutPadding {
                top: 0.0,
                bottom: 8.0,
                left: 12.0,
                right: 3.0,
            },
            4.5,
        ),
    ] {
        let id = LogicalWindowId(5_400_099);
        let mut tree = ContainerTree::new(LayoutConfig {
            space_padding,
            container_padding,
            ..LayoutConfig::default()
        });
        tree.insert_dwindle(&[id], screen);
        let tiled = tree
            .compute_layout(screen)
            .into_values()
            .next()
            .expect("the single tiled window has a rect");
        assert_eq!(
            maximize_target_rect(screen, space_padding, container_padding),
            tiled,
            "space_padding={space_padding:?} container_padding={container_padding}"
        );
    }
}

#[test]
fn maximize_layout_insets_the_target_by_the_space_padding_ring() {
    let ids = [LogicalWindowId(5_400_020), LogicalWindowId(5_400_021)];
    let mut fixture = fixture_for(&ids, WindowLimits::unconstrained());
    fixture.tree = ContainerTree::new(LayoutConfig {
        space_padding: LayoutPadding {
            top: 6.0,
            bottom: 6.0,
            left: 6.0,
            right: 6.0,
        },
        offscreen_corner: crate::OffscreenCorner::BottomRight,
        ..LayoutConfig::default()
    });
    fixture.tree.insert_dwindle(&ids, fixture.screen);
    let mut memory = LayoutMemory::default();
    let screen = Rect::new(0.0, 25.0, 1000.0, 750.0);
    fixture.screen = screen;
    fixture.state.borrow_mut().events.clear();
    let mut parked_return_frames = BTreeMap::new();

    apply_maximize_layout(
        crate::layout::MaximizeLayoutContext {
            window_ids: &ids,
            target: ids[0],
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

    let target = Rect::new(12.0, 37.0, 976.0, 726.0);
    assert_eq!(fixture.state.borrow().windows[&ids[0]].frame, Some(target));
    assert_eq!(
        target,
        maximize_target_rect(
            screen,
            LayoutPadding {
                top: 6.0,
                bottom: 6.0,
                left: 6.0,
                right: 6.0,
            },
            fixture.tree.config.container_padding,
        )
    );
    // Parking, the visibility check and the returned frames still use the
    // un-inset screen bounds.
    let other_size = fixture.state.borrow().windows[&ids[1]]
        .frame
        .expect("other window had a frame")
        .size;
    assert_eq!(
        fixture.state.borrow().windows[&ids[1]].frame,
        Some(crate::layout::calculate_offscreen_rect(
            other_size,
            screen,
            crate::OffscreenCorner::BottomRight,
        ))
    );
    assert_eq!(
        parked_return_frames.get(&ids[1]).copied(),
        Some(Rect::new(500.0, 400.0, 640.0, 480.0)),
        "the parked window keeps its pre-maximize frame for exit"
    );
}

#[test]
fn maximize_layout_places_the_target_on_the_visible_frame_and_parks_others_at_the_configured_corner()
 {
    let ids = [LogicalWindowId(5_400_001), LogicalWindowId(5_400_002)];
    let target_from = Rect::new(100.0, 100.0, 640.0, 480.0);
    let (mut fixture, screen, mut memory, mut parked_return_frames) =
        animated_maximize_fixture(&ids, 0.0, target_from);
    let target_to = maximize_target_rect(
        screen,
        fixture.tree.config.space_padding,
        fixture.tree.config.container_padding,
    );

    let report = apply_maximize_layout(
        crate::layout::MaximizeLayoutContext {
            window_ids: &ids,
            target: ids[0],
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

    let target_park = crate::layout::calculate_offscreen_rect(
        target_from.size,
        screen,
        crate::OffscreenCorner::BottomRight,
    );
    assert_eq!(
        fixture.state.borrow().windows[&ids[0]].frame,
        Some(target_park),
        "the real target parks behind its Transition cover"
    );
    assert_eq!(report.standin_cover_flights.len(), 1);
    assert_eq!(
        report.standin_cover_flights[0],
        crate::StandInCoverFlight {
            window_id: ids[0],
            from: target_from,
            to: target_to,
            intent: crate::FlightIntent::Land,
        }
    );
    let initial_events = fixture.state.borrow().events.clone();
    assert!(
        initial_events
            .iter()
            .any(|event| event == "standin:present:5400001"),
        "target cover presents first: {initial_events:?}"
    );
    assert_eq!(
        fixture.state.borrow().windows[&ids[0]].frame,
        Some(target_park)
    );
    let other_size = fixture.state.borrow().windows[&ids[1]]
        .frame
        .expect("other window had a frame")
        .size;
    let expected_park = crate::layout::calculate_offscreen_rect(
        other_size,
        screen,
        crate::OffscreenCorner::BottomRight,
    );
    assert_eq!(
        fixture.state.borrow().windows[&ids[1]].frame,
        Some(expected_park)
    );
    assert_eq!(report.writes, 2);
    // A Maximize target that stays on one display with the animation switches
    // on keeps the application's own tween; its neighbours park instantly, so
    // the visible frame morphs while the hidden windows cannot flash.
    let target_result = report
        .window_results
        .iter()
        .find(|result| result.window_id == ids[0])
        .expect("the target reported");
    assert_eq!(target_result.transition.kind, TransitionKind::Instant);
    assert_eq!(target_result.transition.from, Some(target_from));
    assert_eq!(target_result.transition.to, target_to);
    let parked_result = report
        .window_results
        .iter()
        .find(|result| result.window_id == ids[1])
        .expect("the parked window reported");
    assert_eq!(parked_result.transition.kind, TransitionKind::Instant);
    let events = fixture.state.borrow().events.clone();
    let present = events
        .iter()
        .position(|event| event == "standin:present:5400001")
        .expect("maximize target cover presents first");
    let park = events
        .iter()
        .position(|event| event == "write:5400002")
        .expect("non-target parked instantly");
    let target = events
        .iter()
        .position(|event| event == "write:5400001")
        .expect("maximize target parks behind its cover");
    assert!(
        present < park && park < target,
        "the cover presents before every park and siblings park before the target: {events:?}"
    );
    assert!(
        events
            .iter()
            .all(|event| !event.starts_with("animated-write:")),
        "no real-window per-frame animation exists"
    );
    assert_eq!(
        parked_return_frames.get(&ids[1]).copied(),
        Some(Rect::new(500.0, 400.0, 640.0, 480.0)),
        "the parked window keeps its pre-maximize frame for exit"
    );
}

#[test]
fn maximize_layout_retries_a_refused_target_without_reading_back() {
    let id = LogicalWindowId(5_400_003);
    let mut fixture = fixture(id, WindowLimits::unconstrained());
    let mut memory = LayoutMemory::default();
    let screen = Rect::new(0.0, 25.0, 1000.0, 750.0);
    fixture.screen = screen;
    fixture.state.borrow_mut().rejected_window = Some(id);
    let mut parked_return_frames = BTreeMap::new();

    let first = apply_maximize_layout(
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
    assert_eq!(first.writes, 1);
    assert_eq!(first.errors, 1);
    fixture.state.borrow_mut().rejected_window = None;
    fixture.state.borrow_mut().events.clear();

    let second = apply_maximize_layout(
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

    assert_eq!(second.writes, 1);
    assert!(second.accepted_windows.contains(&id));
    assert!(
        fixture
            .state
            .borrow()
            .events
            .iter()
            .all(|event| event != "read:frame:5400003"),
        "maximize retry uses the recorded effect, not a frame readback"
    );
}

#[test]
fn maximize_layout_leaves_a_dialog_and_open_panel_visible() {
    let ids = [
        LogicalWindowId(5_400_010),
        LogicalWindowId(5_400_011),
        LogicalWindowId(5_400_012),
    ];
    let mut fixture = fixture_for(&ids, WindowLimits::unconstrained());
    let dialog_frame = Rect::new(300.0, 200.0, 420.0, 180.0);
    fixture
        .state
        .borrow_mut()
        .windows
        .get_mut(&ids[1])
        .unwrap()
        .subrole = Some(["AX", "Dialog"].concat());
    fixture
        .state
        .borrow_mut()
        .windows
        .get_mut(&ids[1])
        .unwrap()
        .frame = Some(dialog_frame);
    fixture
        .state
        .borrow_mut()
        .windows
        .get_mut(&ids[2])
        .unwrap()
        .frame = Some(dialog_frame);
    fixture
        .state
        .borrow_mut()
        .windows
        .get_mut(&ids[2])
        .unwrap()
        .identifier = Some("save-panel".into());
    let screen = Rect::new(0.0, 25.0, 1000.0, 750.0);
    let mut memory = LayoutMemory::default();
    let mut parked_return_frames = BTreeMap::new();

    let report = apply_maximize_layout(
        crate::layout::MaximizeLayoutContext {
            window_ids: &ids,
            target: ids[0],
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

    assert_eq!(report.writes, 1, "only the target is written");
    assert_eq!(
        fixture.state.borrow().windows[&ids[1]].frame,
        Some(dialog_frame),
        "a dialog keeps its frame"
    );
    assert_eq!(
        fixture.state.borrow().windows[&ids[2]].frame,
        Some(dialog_frame),
        "an open/save panel keeps its frame even with a standard-window subrole"
    );
    for passed in [ids[1], ids[2]] {
        assert_eq!(
            report
                .window_results
                .iter()
                .find(|result| result.window_id == passed)
                .map(|result| result.status.clone()),
            Some(LayoutWindowStatus::Skipped(
                LayoutWindowReason::MaximizeWindowPassedThrough
            ))
        );
        assert!(
            !parked_return_frames.contains_key(&passed),
            "passed-through panels are not recorded as parked"
        );
    }
}

/// Maximize exit restores the target and the parked neighbours the same way
/// entry moved them: the target keeps its tween when configuration allows it,
/// while a neighbour pulled back from its offscreen park stays instant.
#[test]
fn maximize_exit_animates_the_restored_target_and_keeps_parked_neighbours_instant() {
    let ids = MAXIMIZE_ANIMATED_IDS;
    let maximized = Rect::new(0.0, 25.0, 1000.0, 750.0);
    let target_return = Rect::new(100.0, 100.0, 640.0, 480.0);
    let (mut fixture, screen, mut memory, _) = animated_maximize_fixture(&ids, 0.0, maximized);
    let config = fixture.tree.config.clone();
    fixture.state.borrow_mut().events.clear();

    let placements = [
        MaximizeExitPlacement {
            window_id: ids[0],
            state: WindowTileState::Normal {
                frame: target_return,
            },
        },
        MaximizeExitPlacement {
            window_id: ids[1],
            state: WindowTileState::Normal {
                frame: Rect::new(500.0, 400.0, 640.0, 480.0),
            },
        },
    ];
    let report = apply_maximize_exit_placements(
        ids[0],
        &placements,
        screen,
        &config,
        &fixture.writer,
        &fixture.diagnostics,
        &mut fixture.standins,
        &mut memory,
    );

    let target = report
        .window_results
        .iter()
        .find(|result| result.window_id == ids[0])
        .expect("restored target reported");
    assert_eq!(target.transition.kind, TransitionKind::Instant);
    assert_eq!(target.transition.from, Some(maximized));
    assert_eq!(target.transition.to, target_return);
    // Both target and sibling glide simultaneously in the same pass: target
    // shrinks to `target_return` while the parked sibling slides in from its
    // offscreen push-out origin.
    assert_eq!(report.standin_cover_flights.len(), 2);
    assert_eq!(report.standin_cover_flights[0].window_id, ids[0]);
    assert_eq!(
        report.standin_cover_flights[0].intent,
        crate::FlightIntent::Land
    );
    assert_eq!(report.standin_cover_flights[1].window_id, ids[1]);
    assert_eq!(
        report.standin_cover_flights[1].intent,
        crate::FlightIntent::Land
    );
    assert!(
        !crate::frame_is_visible(report.standin_cover_flights[1].from, &[screen]),
        "the sibling starts from its offscreen push-out origin"
    );
    let events = fixture.state.borrow().events.clone();
    assert!(
        events
            .iter()
            .any(|event| event == "standin:present:5400001"),
        "the restored target flies a Transition cover: {events:?}"
    );
    assert!(
        events
            .iter()
            .any(|event| event == "standin:present:5400002"),
        "the sibling presents a Transition cover at its push-out origin: {events:?}"
    );
    assert!(
        events.iter().any(|event| event == "write:5400001"),
        "the restored target's real window parks behind its cover: {events:?}"
    );
    assert!(
        !events.iter().any(|event| event == "write:5400002"),
        "the already-parked sibling needs no park write before sliding back in: {events:?}"
    );
    assert!(
        events
            .iter()
            .all(|event| !event.starts_with("animated-write:")),
        "no real-window per-frame animation exists: {events:?}"
    );
}

/// The same exit plan with either animation switch off falls back to the
/// instant baseline, so a user who disabled animation sees no tween.
#[test]
fn maximize_exit_writes_instantly_when_animation_is_disabled() {
    for disabled in [
        LayoutConfig {
            window_frame_animation: false,
            ..LayoutConfig::default()
        },
        LayoutConfig {
            layout_transition_animation: false,
            ..LayoutConfig::default()
        },
        LayoutConfig {
            layout_transition_duration_ms: 0,
            ..LayoutConfig::default()
        },
    ] {
        let ids = MAXIMIZE_ANIMATED_IDS;
        let maximized = Rect::new(0.0, 25.0, 1000.0, 750.0);
        let target_return = Rect::new(100.0, 100.0, 640.0, 480.0);
        let (mut fixture, screen, mut memory, _) = animated_maximize_fixture(&ids, 0.0, maximized);
        fixture.state.borrow_mut().events.clear();

        let placements = [MaximizeExitPlacement {
            window_id: ids[0],
            state: WindowTileState::Normal {
                frame: target_return,
            },
        }];
        let report = apply_maximize_exit_placements(
            ids[0],
            &placements,
            screen,
            &disabled,
            &fixture.writer,
            &fixture.diagnostics,
            &mut fixture.standins,
            &mut memory,
        );

        assert_eq!(
            report.window_results[0].transition.kind,
            TransitionKind::Instant
        );
        let events = fixture.state.borrow().events.clone();
        assert!(
            events.iter().any(|event| event == "write:5400001"),
            "disabled animation writes instantly: {events:?}"
        );
        assert!(
            events
                .iter()
                .all(|event| !event.starts_with("animated-write:")),
            "disabled animation must not emit a tween write: {events:?}"
        );
    }
}

/// A Maximize target whose remembered leg leaves the display cannot animate:
/// the `from` frame is the last applied geometry, and an off-screen start would
/// tween across the desk edge.
#[test]
fn maximize_layout_keeps_the_target_instant_when_its_previous_frame_is_off_screen() {
    let ids = MAXIMIZE_ANIMATED_IDS;
    let (mut fixture, screen, _, mut parked_return_frames) =
        animated_maximize_fixture(&ids, 0.0, Rect::new(100.0, 100.0, 640.0, 480.0));
    let mut memory = LayoutMemory::default();
    memory.record_applied(
        ids[0],
        LayoutEffect::PlaceRealWindow(Rect::new(5_000.0, 5_000.0, 640.0, 480.0)),
    );

    let report = apply_maximize_layout(
        crate::layout::MaximizeLayoutContext {
            window_ids: &ids,
            target: ids[0],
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

    assert_eq!(
        report.window_results[0].transition.kind,
        TransitionKind::Instant
    );
    assert!(
        fixture
            .state
            .borrow()
            .events
            .iter()
            .all(|event| !event.starts_with("animated-write:")),
        "an off-screen start never tweens"
    );
}

/// Only the target tweens. A neighbour whose remembered effect happens to be a
/// visible frame — a refused entry park, a rebuilt Layout Memory — must still
/// unpark instantly, because the identity of the Maximize target is the fact
/// the policy keys on, not the shape of the leg.
#[test]
fn maximize_exit_keeps_a_neighbour_instant_even_when_its_remembered_leg_is_visible() {
    let ids = MAXIMIZE_ANIMATED_IDS;
    let maximized = Rect::new(0.0, 25.0, 1000.0, 750.0);
    let target_return = Rect::new(100.0, 100.0, 640.0, 480.0);
    let neighbour_return = Rect::new(500.0, 400.0, 640.0, 480.0);
    let (mut fixture, screen, _, _) = animated_maximize_fixture(&ids, 0.0, maximized);
    let config = fixture.tree.config.clone();
    let mut memory = LayoutMemory::default();
    memory.record_applied(ids[0], LayoutEffect::PlaceRealWindow(maximized));
    memory.record_applied(
        ids[1],
        LayoutEffect::PlaceRealWindow(Rect::new(60.0, 60.0, 300.0, 200.0)),
    );
    fixture.state.borrow_mut().events.clear();

    let placements = [
        MaximizeExitPlacement {
            window_id: ids[0],
            state: WindowTileState::Normal {
                frame: target_return,
            },
        },
        MaximizeExitPlacement {
            window_id: ids[1],
            state: WindowTileState::Normal {
                frame: neighbour_return,
            },
        },
    ];
    let report = apply_maximize_exit_placements(
        ids[0],
        &placements,
        screen,
        &config,
        &fixture.writer,
        &fixture.diagnostics,
        &mut fixture.standins,
        &mut memory,
    );

    assert_eq!(
        report
            .window_results
            .iter()
            .find(|result| result.window_id == ids[0])
            .map(|result| result.transition.kind),
        Some(TransitionKind::Instant)
    );
    assert_eq!(
        report
            .window_results
            .iter()
            .find(|result| result.window_id == ids[1])
            .map(|result| result.transition.kind),
        Some(TransitionKind::Instant),
        "a non-target window never real-window-tweens; its pull-back rides a cover flight"
    );
    assert!(
        report
            .standin_cover_flights
            .iter()
            .any(|flight| flight.window_id == ids[1] && flight.intent == crate::FlightIntent::Land),
        "the sibling glides back from offscreen in the same pass"
    );
}

#[test]
fn push_out_rect_for_sibling_covers_all_eight_directions_and_floating_overlap() {
    let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
    let max_rect = Rect::new(10.0, 10.0, 980.0, 780.0);
    let target = Rect::new(350.0, 250.0, 300.0, 300.0);

    let cases = [
        (
            "left",
            Rect::new(50.0, 250.0, 280.0, 300.0),
            true,
            false,
            false,
            false,
        ),
        (
            "right",
            Rect::new(670.0, 250.0, 280.0, 300.0),
            false,
            true,
            false,
            false,
        ),
        (
            "top",
            Rect::new(350.0, 20.0, 300.0, 210.0),
            false,
            false,
            true,
            false,
        ),
        (
            "bottom",
            Rect::new(350.0, 570.0, 300.0, 210.0),
            false,
            false,
            false,
            true,
        ),
        (
            "top-left",
            Rect::new(50.0, 20.0, 280.0, 210.0),
            true,
            false,
            true,
            false,
        ),
        (
            "top-right",
            Rect::new(670.0, 20.0, 280.0, 210.0),
            false,
            true,
            true,
            false,
        ),
        (
            "bottom-left",
            Rect::new(50.0, 570.0, 280.0, 210.0),
            true,
            false,
            false,
            true,
        ),
        (
            "bottom-right",
            Rect::new(670.0, 570.0, 280.0, 210.0),
            false,
            true,
            false,
            true,
        ),
    ];
    for (label, sib, expect_left, expect_right, expect_top, expect_bottom) in cases {
        let out = crate::push_out_rect_for_sibling(target, max_rect, screen, sib);
        assert!(
            !crate::frame_is_visible(out, &[screen]),
            "{label}: pushed-out rect must leave screen_bounds: {out:?}"
        );
        if expect_left {
            assert!(
                out.origin.x + out.size.width <= screen.origin.x,
                "{label}: {out:?}"
            );
        }
        if expect_right {
            assert!(
                out.origin.x >= screen.origin.x + screen.size.width,
                "{label}: {out:?}"
            );
        }
        if expect_top {
            assert!(
                out.origin.y + out.size.height <= screen.origin.y,
                "{label}: {out:?}"
            );
        }
        if expect_bottom {
            assert!(
                out.origin.y >= screen.origin.y + screen.size.height,
                "{label}: {out:?}"
            );
        }
    }

    // Overlapping ordinary floating window still pushes cleanly offscreen.
    let overlapping_float = Rect::new(420.0, 260.0, 250.0, 200.0);
    let out = crate::push_out_rect_for_sibling(target, max_rect, screen, overlapping_float);
    assert!(
        !crate::frame_is_visible(out, &[screen]),
        "overlapping floating window must push cleanly offscreen: {out:?}"
    );
}
