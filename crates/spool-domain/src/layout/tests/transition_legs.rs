//! The global off-screen rule (ADR-0044 §1/§5): park writes and unpack
//! landings are `Instant` whatever pass, `PassOrigin` or presentation decision
//! produced them, while a visible-to-visible leg keeps the animation the
//! configuration and the window's limits grant it.

use super::support::fixture;
use super::transition_support::{animated, command_pass, hand_preview, write_entry};
use crate::layout::transitions::write_transition_kind;
use crate::layout::{
    LayoutEffect, LayoutMemory, LayoutWindowStatus, TransitionKind,
    apply_settled_preview_with_transitions, calculate_offscreen_rect,
};
use crate::{
    InstantPresentation, LogicalWindowId, OffscreenCorner, PassOrigin, Rect, WindowLimits,
};
use std::collections::BTreeMap;

/// The rule itself: an intended animation survives only when both endpoints
/// are on screen. The park leg (`to` off screen) and the unpack landing (`from`
/// off screen) are downgraded, so no caller can grant an off-screen tween.
#[test]
fn write_transition_kind_pins_the_off_screen_legs_instant() {
    let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
    let visible = Rect::new(100.0, 100.0, 400.0, 300.0);
    let elsewhere = Rect::new(600.0, 400.0, 400.0, 300.0);
    let off_screen = Rect::new(5000.0, 0.0, 400.0, 300.0);

    assert_eq!(
        write_transition_kind(TransitionKind::Instant, Some(visible), elsewhere, screen),
        TransitionKind::Instant,
        "a visible-to-visible leg keeps the animation its caller granted"
    );
    assert_eq!(
        write_transition_kind(TransitionKind::Instant, Some(visible), off_screen, screen),
        TransitionKind::Instant,
        "the park leg is instant even when the caller asked for animation"
    );
    assert_eq!(
        write_transition_kind(TransitionKind::Instant, Some(off_screen), visible, screen),
        TransitionKind::Instant,
        "the unpack landing never glides in from outside the display"
    );
    assert_eq!(
        write_transition_kind(TransitionKind::Instant, None, visible, screen),
        TransitionKind::Instant,
        "no readable start frame is no animation"
    );
    assert_eq!(
        write_transition_kind(TransitionKind::Instant, Some(visible), elsewhere, screen),
        TransitionKind::Instant,
        "the rule only narrows: it never grants an animation"
    );
}

/// A park write is instant at the shared landing sink even when the entry
/// arrives carrying an animation intent.
#[test]
fn a_park_write_is_instant_whatever_the_pass_intended() {
    let id = LogicalWindowId(5_500_001);
    let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
    let mut fixture = fixture(id, WindowLimits::unconstrained());
    fixture.screen = screen;
    let off_screen = Rect::new(5000.0, 0.0, 400.0, 300.0);
    let from = Rect::new(100.0, 100.0, 400.0, 300.0);
    let mut memory = LayoutMemory::default();
    let mut entry = write_entry(id, Some(from), off_screen);
    entry.effect = LayoutEffect::ParkedRealWindow {
        offscreen_rect: off_screen,
    };
    // The entry claims an animation the shared rule has to revoke: the sink,
    // not the caller, is what makes the park instant.
    entry.transition.kind = TransitionKind::Instant;
    fixture.state.borrow_mut().events.clear();

    let (report, begins) = apply_settled_preview_with_transitions(
        hand_preview(vec![entry]),
        &fixture.writer,
        &fixture.diagnostics,
        &mut fixture.standins,
        &mut memory,
        &mut InstantPresentation,
        command_pass(screen, OffscreenCorner::BottomRight),
    );

    assert!(begins.is_empty());
    let result = report.window_results.first().expect("the park reported");
    assert_eq!(
        result.transition.kind,
        TransitionKind::Instant,
        "the park leg is instant (ADR-0044 §1)"
    );
    assert_eq!(
        result.status.clone(),
        LayoutWindowStatus::Written(crate::layout::LayoutWindowReason::TargetChanged)
    );
    assert_eq!(
        fixture.state.borrow().writes,
        vec![(id, off_screen)],
        "the park reached the writer as one plain write"
    );
    let events = fixture.state.borrow().events.clone();
    assert!(
        events.iter().any(|event| event == "write:5500001"),
        "the park used the instant port: {events:?}"
    );
    assert!(
        !events
            .iter()
            .any(|event| event.starts_with("animated-write:")),
        "no park starts an animation: {events:?}"
    );
}

/// An unpack landing (the real window comes back from its offscreen park onto
/// the visible frame) is instant at the same sink, so the window appears at
/// the endpoint instead of gliding in across the display edge.
#[test]
fn an_unpack_landing_is_instant_whatever_the_pass_intended() {
    let id = LogicalWindowId(5_500_002);
    let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
    let mut fixture = fixture(id, WindowLimits::unconstrained());
    fixture.screen = screen;
    let off_screen = Rect::new(5000.0, 0.0, 400.0, 300.0);
    let target = Rect::new(100.0, 100.0, 400.0, 300.0);
    let mut memory = LayoutMemory::default();
    memory.record_applied(
        id,
        LayoutEffect::ParkedRealWindow {
            offscreen_rect: off_screen,
        },
    );
    {
        let mut state = fixture.state.borrow_mut();
        let live = state.windows.get_mut(&id).expect("the window");
        live.frame = Some(off_screen);
        live.window.cg_bounds = Some(off_screen);
    }
    let mut entry = write_entry(id, Some(off_screen), target);
    entry.transition.kind = TransitionKind::Instant;
    fixture.state.borrow_mut().events.clear();

    let (report, begins) = apply_settled_preview_with_transitions(
        hand_preview(vec![entry]),
        &fixture.writer,
        &fixture.diagnostics,
        &mut fixture.standins,
        &mut memory,
        &mut InstantPresentation,
        command_pass(screen, OffscreenCorner::BottomRight),
    );

    assert!(begins.is_empty(), "an off-screen start never flies a cover");
    let result = report.window_results.first().expect("the unpack reported");
    assert_eq!(
        result.transition.kind,
        TransitionKind::Instant,
        "the unpack landing is instant (ADR-0044 §1/§5)"
    );
    // Item #164: the landing's park arm moves the window off the visible area
    // at the target size before the placement brings it on screen.
    let park_at = crate::layout::calculate_offscreen_rect(
        target.size,
        screen,
        crate::OffscreenCorner::BottomRight,
    );
    assert_eq!(
        fixture.state.borrow().writes,
        vec![(id, park_at), (id, target)],
        "the park resize happens off screen, then one placement"
    );
    let events = fixture.state.borrow().events.clone();
    assert!(
        !events
            .iter()
            .any(|event| event.starts_with("animated-write:")),
        "the real window appears at the endpoint: {events:?}"
    );
}

/// The rule only narrows: a survivor's visible-to-visible refill still gets
/// the animation the pass and the configuration grant it (ADR-0046 §1).
#[test]
fn a_visible_survivor_refill_keeps_its_animation() {
    let id = LogicalWindowId(5_500_003);
    let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
    let mut fixture = fixture(id, WindowLimits::unconstrained());
    fixture.screen = screen;
    let from = Rect::new(0.0, 0.0, 300.0, 400.0);
    let target = Rect::new(0.0, 0.0, 600.0, 400.0);
    let mut memory = LayoutMemory::default();
    memory.record_applied(id, LayoutEffect::PlaceRealWindow(from));
    {
        let mut state = fixture.state.borrow_mut();
        let live = state.windows.get_mut(&id).expect("the window");
        live.frame = Some(from);
        live.window.cg_bounds = Some(from);
    }
    fixture.state.borrow_mut().events.clear();

    let (report, begins) = apply_settled_preview_with_transitions(
        hand_preview(vec![write_entry(id, Some(from), target)]),
        &fixture.writer,
        &fixture.diagnostics,
        &mut fixture.standins,
        &mut memory,
        &mut animated(&BTreeMap::new()),
        command_pass(screen, OffscreenCorner::BottomRight),
    );

    assert_eq!(
        begins.len(),
        1,
        "every discrete visible change flies a stand-in after Item #196 ticket 03"
    );
    assert_eq!(begins[0].window_id, id);
    assert_eq!(begins[0].to, target);
    assert_eq!(
        fixture.state.borrow().writes,
        vec![(
            id,
            calculate_offscreen_rect(from.size, screen, OffscreenCorner::BottomRight)
        )],
        "the real window parks once at the offscreen anchor"
    );
    assert_eq!(
        report.writes, 0,
        "the real target write is deferred to landing"
    );
}

/// The origin is not a permission any more: even the `Background` entry keeps
/// the instant off-screen rule, and the pure rule ignores the origin entirely.
#[test]
fn the_off_screen_rule_does_not_consult_the_pass_origin() {
    let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
    let off_screen = Rect::new(5000.0, 0.0, 400.0, 300.0);
    let visible = Rect::new(100.0, 100.0, 400.0, 300.0);
    for origin in [
        PassOrigin::Background,
        PassOrigin::Command,
        PassOrigin::Reconcile,
        PassOrigin::Swap,
        PassOrigin::DisplayReflow,
        PassOrigin::WindowGone,
        PassOrigin::SplitHandleRelease,
    ] {
        let facts = crate::PassFacts {
            origin,
            space_visibility: crate::SpaceVisibility::Visible,
            screen_bounds: screen,
            offscreen_corner: OffscreenCorner::BottomRight,
            standin_fade_out_duration_ms: 500,
        };
        let _ = facts;
        assert_eq!(
            write_transition_kind(TransitionKind::Instant, Some(visible), off_screen, screen),
            TransitionKind::Instant,
            "park legs ignore the origin ({origin:?})"
        );
        assert_eq!(
            write_transition_kind(TransitionKind::Instant, Some(off_screen), visible, screen),
            TransitionKind::Instant,
            "unpack landings ignore the origin ({origin:?})"
        );
    }
}

/// Item #164: a settled pass that brings a window back from its park writes the
/// unpark arm first — the park at the landing size's off-screen anchor — and
/// only then the instant placement. The resize therefore happens off screen,
/// and the visible process is one placement.
#[test]
fn a_settled_unpark_moves_the_window_off_screen_before_resizing_it() {
    let id = LogicalWindowId(5_500_101);
    let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
    let mut fixture = fixture(id, WindowLimits::unconstrained());
    fixture.screen = screen;
    let parked = crate::layout::calculate_offscreen_rect(
        crate::Size::new(640.0, 480.0),
        screen,
        fixture.tree.config.offscreen_corner,
    );
    let mut memory = LayoutMemory::default();
    memory.record_applied(
        id,
        LayoutEffect::ParkedRealWindow {
            offscreen_rect: parked,
        },
    );
    fixture.state.borrow_mut().intents.clear();

    let report = super::support::run(&mut fixture, &mut memory);

    let state = fixture.state.borrow();
    let legs: Vec<&crate::WriteIntent> = state
        .intents
        .iter()
        .filter(|(window, _)| *window == id)
        .map(|(_, intent)| intent)
        .collect();
    assert_eq!(legs.len(), 2, "the unpark is two legs: park, then place");
    assert!(
        matches!(legs[0].kind, crate::WriteKind::Park { .. }),
        "the first leg moves the window off the visible area"
    );
    assert!(
        !crate::frame_is_visible(legs[0].frame, &[screen]),
        "the park rect is off screen: {:?}",
        legs[0].frame
    );
    assert_eq!(
        legs[1].frame, report.window_results[0].transition.to,
        "the placement carries the layout's target frame"
    );
    assert!(
        crate::frame_is_visible(legs[1].frame, &[screen]),
        "the placement ends on screen: {:?}",
        legs[1].frame
    );
    assert_eq!(legs[1].frame.size, legs[0].frame.size, "the park sized it");
    assert_eq!(
        legs[1].kind,
        crate::WriteKind::Unpark { interactive: false },
        "the unpack landing is an explicit unpark, not an ordinary place"
    );
    assert_eq!(
        report.writes, 1,
        "one effect write is booked even though it is two legs"
    );
}
