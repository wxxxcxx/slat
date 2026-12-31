//! The persistent-static-stand-in routing (ADR-0044 §1, 2026-12-04
//! Amendment, item #138b): a resident Snapshot Proxy starts from the same
//! four-branch predicate as an in-flight stand-in — never short-circuited
//! ahead of it — with the accommodation judgment aimed at the proxy rect.

use super::tests::{begin, rect};
use super::*;
use crate::legacy::layout_presentation::{CompletionDisposition, PresentationDecision};
use crate::legacy::{LogicalWindowId, Rect};

//
// The decision-level four-branch routing for a resident Snapshot Proxy:
// `decide_for_pass` must not short-circuit the proxy effect to an instant
// write; the proxy rect is the accommodation target and the flight target.

fn proxy_effect(proxy_rect: Rect, offscreen_rect: Rect) -> crate::legacy::LayoutEffect {
    crate::legacy::LayoutEffect::SnapshotProxy {
        proxy_rect,
        offscreen_rect,
        target_aspect_ratio: 1.0,
        best_capture_size: proxy_rect.size,
    }
}

fn unaccommodated_proxy_effect() -> crate::legacy::LayoutEffect {
    proxy_effect(
        rect(250.0, 0.0, 100.0, 100.0),
        rect(5000.0, 5000.0, 100.0, 100.0),
    )
}

fn unaccommodated_limits() -> crate::legacy::WindowLimits {
    crate::legacy::WindowLimits {
        min_width: Some(500.0),
        min_height: Some(500.0),
        min_width_known: true,
        min_height_known: true,
        ..crate::legacy::WindowLimits::unconstrained()
    }
}

fn command_pass_with(screen: Rect) -> crate::legacy::PassFacts {
    crate::legacy::PassFacts {
        origin: crate::legacy::PassOrigin::Swap,
        space_visibility: crate::legacy::SpaceVisibility::Visible,
        screen_bounds: screen,
        offscreen_corner: crate::legacy::OffscreenCorner::BottomRight,
        standin_fade_out_duration_ms: 500,
    }
}

/// Adjudication 1 (放不下支): a resident proxy whose new proxy rect
/// violates the window's limits flies its own AppKit tween toward the new
/// proxy rect — not an instant write, not a cover_and_park begin, and the
/// real window's offscreen park stays out of the decision (instant write,
/// invisible).
#[test]
fn resident_proxy_unaccommodated_routes_a_stand_in_flight_to_the_proxy_rect() {
    let screen = rect(0.0, 0.0, 1000.0, 800.0);
    let old_proxy = rect(0.0, 0.0, 100.0, 100.0);
    let new_proxy = rect(250.0, 0.0, 100.0, 100.0);
    let offscreen = rect(5000.0, 5000.0, 100.0, 100.0);
    let mut native = NativeAnim::default();
    // Unknown minima, projected by the caller through
    // persistent_stand_in_limits against the live (parked capture) frame:
    // the 100×100 target cannot hold a 500×500 minimum.
    let limits = crate::legacy::WindowLimits {
        min_width: Some(500.0),
        min_height: Some(500.0),
        min_width_known: true,
        min_height_known: true,
        ..crate::legacy::WindowLimits::unconstrained()
    };
    let decision = native.decide_for_pass(
        LogicalWindowId(20),
        proxy_effect(new_proxy, offscreen),
        Some(old_proxy),
        &command_pass_with(screen),
        limits,
        true,
        crate::legacy::LayoutChangeKind::TargetChanged,
    );
    let PresentationDecision::Begin { from, running } = decision else {
        panic!("the unaccommodated resident proxy flies: {decision:?}");
    };
    assert_eq!(from, old_proxy, "the flight starts from the proxy's rect");
    assert!(!running, "a fresh episode, not a retarget");
    native.began(&[begin(LogicalWindowId(20), old_proxy, new_proxy)]);
    let pending = native.pending_stand_in_flights();
    assert_eq!(pending.len(), 1, "one AppKit flight");
    assert_eq!(
        pending[0].target, new_proxy,
        "the flight carries the new proxy rect, never the offscreen park"
    );
}

/// Adjudication 1 (放得下支): a resident proxy whose new proxy rect fits
/// the window's limits routes a landing flight — the proxy flies to the
/// proxy rect (== container rect) and the endpoint switches identity via
/// the two-phase landing (FlightIntent::Land, `CompletionDisposition::Land`).
#[test]
fn resident_proxy_accommodated_routes_a_landing_flight() {
    let screen = rect(0.0, 0.0, 1000.0, 800.0);
    let old_proxy = rect(0.0, 0.0, 100.0, 100.0);
    let new_proxy = rect(400.0, 0.0, 100.0, 100.0);
    let offscreen = rect(5000.0, 5000.0, 100.0, 100.0);
    let mut native = NativeAnim::default();
    let limits = crate::legacy::WindowLimits::unconstrained();
    let decision = native.decide_for_pass(
        LogicalWindowId(21),
        proxy_effect(new_proxy, offscreen),
        Some(old_proxy),
        &command_pass_with(screen),
        limits,
        true,
        crate::legacy::LayoutChangeKind::TargetChanged,
    );
    let PresentationDecision::Begin { from, .. } = decision else {
        panic!("the accommodated resident proxy flies: {decision:?}");
    };
    assert_eq!(from, old_proxy);
    native.began(&[begin(LogicalWindowId(21), old_proxy, new_proxy)]);
    let _ = native.pending_stand_in_flights();
    // The completed flight lands the real window (endpoint identity
    // switch), the same two-phase landing the park path runs.
    assert_eq!(
        native.notify_animation_completed(LogicalWindowId(21)),
        CompletionDisposition::Land
    );
    let tick = native.next_landing().expect("one landing per boundary");
    assert_eq!(tick.window_id, LogicalWindowId(21));
    assert_eq!(tick.rect, new_proxy);
}

/// Adjudication 1's negative: without the resident-proxy fact the proxy
/// effect keeps today's instant write (the narrowing the amendment
/// removes) — the identity comes only from the memory/presenter fact.
#[test]
fn a_proxy_effect_without_the_resident_fact_still_writes_instantly() {
    let screen = rect(0.0, 0.0, 1000.0, 800.0);
    let mut native = NativeAnim::default();
    let decision = native.decide_for_pass(
        LogicalWindowId(22),
        proxy_effect(
            rect(250.0, 0.0, 100.0, 100.0),
            rect(5000.0, 5000.0, 100.0, 100.0),
        ),
        Some(rect(0.0, 0.0, 100.0, 100.0)),
        &command_pass_with(screen),
        crate::legacy::WindowLimits::unconstrained(),
        false,
        crate::legacy::LayoutChangeKind::TargetChanged,
    );
    assert!(matches!(
        decision,
        PresentationDecision::Begin { running: false, .. }
    ));
    assert!(!native.is_idle() || native.has_claim(LogicalWindowId(22)));
}

/// Adjudication 1's third shape: a resident proxy whose fresh evaluation
/// flipped to a fitting real window (`PlaceRealWindow`) routes the landing
/// flight — the proxy flies to the container rect and lands the real
/// window there (the endpoint switch), not an instant write.
#[test]
fn resident_proxy_with_a_fitting_real_target_routes_the_landing_flight() {
    let screen = rect(0.0, 0.0, 1000.0, 800.0);
    let old_proxy = rect(0.0, 0.0, 100.0, 100.0);
    let container = rect(400.0, 0.0, 300.0, 300.0);
    let mut native = NativeAnim::default();
    let decision = native.decide_for_pass(
        LogicalWindowId(23),
        crate::legacy::LayoutEffect::PlaceRealWindow(container),
        Some(old_proxy),
        &command_pass_with(screen),
        crate::legacy::WindowLimits::unconstrained(),
        true,
        crate::legacy::LayoutChangeKind::TargetChanged,
    );
    let PresentationDecision::Begin { from, .. } = decision else {
        panic!("the recovered container lands the real window: {decision:?}");
    };
    assert_eq!(from, old_proxy);
    native.began(&[begin(LogicalWindowId(23), old_proxy, container)]);
    let _ = native.pending_stand_in_flights();
    assert_eq!(
        native.notify_animation_completed(LogicalWindowId(23)),
        CompletionDisposition::Land
    );
    assert_eq!(native.next_landing().expect("landing").rect, container);
}

/// A resident proxy whose effect parks the real window further offscreen
/// (`ParkedRealWindow`) is an instant write: no visible face, nothing to
/// fly (the ADR's offscreen-leg rule).
#[test]
fn resident_proxy_parked_effect_writes_instantly() {
    let screen = rect(0.0, 0.0, 1000.0, 800.0);
    let mut native = NativeAnim::default();
    let decision = native.decide_for_pass(
        LogicalWindowId(24),
        crate::legacy::LayoutEffect::ParkedRealWindow {
            offscreen_rect: rect(5000.0, 5000.0, 100.0, 100.0),
        },
        None,
        &command_pass_with(screen),
        crate::legacy::WindowLimits::unconstrained(),
        true,
        crate::legacy::LayoutChangeKind::TargetChanged,
    );
    assert_eq!(decision, PresentationDecision::Write);
    assert!(native.is_idle());
}

/// Item #138 finding 5 (2026-12-05 adjudication): a resident Snapshot Proxy
/// with no in-flight record is a *new* flight, so the entry gate applies. An
/// animatable origin (`Swap` here) begins the cover flight exactly as the
/// real-window path does.
#[test]
fn resident_proxy_swap_pass_begins_a_cover_flight() {
    let screen = rect(0.0, 0.0, 1000.0, 800.0);
    let mut native = NativeAnim::default();
    let decision = native.decide_for_pass(
        LogicalWindowId(25),
        unaccommodated_proxy_effect(),
        Some(rect(0.0, 0.0, 100.0, 100.0)),
        &command_pass_with(screen),
        unaccommodated_limits(),
        true,
        crate::legacy::LayoutChangeKind::TargetChanged,
    );
    assert!(
        matches!(decision, PresentationDecision::Begin { .. }),
        "an animatable origin begins a new resident flight: {decision:?}"
    );
}

/// Hidden Space pass writes instantly without starting a stand-in flight,
/// while visible Spaces animate target changes regardless of `PassOrigin`.
#[test]
fn resident_proxy_hidden_space_pass_writes_instantly() {
    let screen = rect(0.0, 0.0, 1000.0, 800.0);
    let mut native = NativeAnim::default();
    let pass = crate::legacy::PassFacts {
        origin: crate::legacy::PassOrigin::Background,
        space_visibility: crate::legacy::SpaceVisibility::Hidden,
        screen_bounds: screen,
        offscreen_corner: crate::legacy::OffscreenCorner::BottomRight,
        standin_fade_out_duration_ms: 500,
    };
    let decision = native.decide_for_pass(
        LogicalWindowId(25),
        unaccommodated_proxy_effect(),
        Some(rect(0.0, 0.0, 100.0, 100.0)),
        &pass,
        unaccommodated_limits(),
        true,
        crate::legacy::LayoutChangeKind::TargetChanged,
    );
    assert_eq!(decision, PresentationDecision::Write);
    assert!(native.is_idle(), "no flight may begin on a hidden Space");

    let visible_drift = crate::legacy::PassFacts {
        origin: crate::legacy::PassOrigin::Background,
        space_visibility: crate::legacy::SpaceVisibility::Visible,
        screen_bounds: screen,
        offscreen_corner: crate::legacy::OffscreenCorner::BottomRight,
        standin_fade_out_duration_ms: 500,
    };
    let drift = native.decide_for_pass(
        LogicalWindowId(25),
        unaccommodated_proxy_effect(),
        Some(rect(0.0, 0.0, 100.0, 100.0)),
        &visible_drift,
        unaccommodated_limits(),
        true,
        crate::legacy::LayoutChangeKind::DriftCorrection,
    );
    assert_eq!(drift, PresentationDecision::Write);
    assert!(
        native.is_idle(),
        "drift correction writes directly with EUI"
    );
}

/// Item #138 finding 5's exception: a resident flight already in progress is
/// retargeted whatever the pass origin — the entry gate only stops *new*
/// flights (mirroring the real-window path).
#[test]
fn resident_flight_retargets_from_background() {
    let screen = rect(0.0, 0.0, 1000.0, 800.0);
    let old_proxy = rect(0.0, 0.0, 100.0, 100.0);
    let first_proxy = rect(250.0, 0.0, 100.0, 100.0);
    let second_proxy = rect(400.0, 0.0, 100.0, 100.0);
    let mut native = NativeAnim::default();
    let decision = native.decide_for_pass(
        LogicalWindowId(27),
        proxy_effect(first_proxy, rect(5000.0, 5000.0, 100.0, 100.0)),
        Some(old_proxy),
        &command_pass_with(screen),
        unaccommodated_limits(),
        true,
        crate::legacy::LayoutChangeKind::TargetChanged,
    );
    let PresentationDecision::Begin { from, .. } = decision else {
        panic!("the resident start flies first: {decision:?}");
    };
    native.began(&[begin(LogicalWindowId(27), from, first_proxy)]);

    let background = crate::legacy::PassFacts {
        origin: crate::legacy::PassOrigin::Background,
        space_visibility: crate::legacy::SpaceVisibility::Hidden,
        screen_bounds: screen,
        offscreen_corner: crate::legacy::OffscreenCorner::BottomRight,
        standin_fade_out_duration_ms: 500,
    };
    let decision = native.decide_for_pass(
        LogicalWindowId(27),
        proxy_effect(second_proxy, rect(5000.0, 5000.0, 100.0, 100.0)),
        Some(first_proxy),
        &background,
        unaccommodated_limits(),
        true,
        crate::legacy::LayoutChangeKind::TargetChanged,
    );
    let PresentationDecision::Begin {
        from: retarget_from,
        running,
    } = decision
    else {
        panic!("a running resident flight retargets from Background: {decision:?}");
    };
    assert_eq!(retarget_from, first_proxy);
    assert!(running, "a retarget, not a fresh episode");
}

/// Adjudication 3 (two-frame separation): a resident cover-only flight's
/// visible endpoint is the new proxy rect, not the real window's landing
/// frame. An interruption hands the host no real-window landing at all —
/// the real window keeps its offscreen park while the cover leaves with
/// its Space.
#[test]
fn resident_cover_flight_interruption_has_no_real_window_landing() {
    let screen = rect(0.0, 0.0, 1000.0, 800.0);
    let old_proxy = rect(0.0, 0.0, 100.0, 100.0);
    let new_proxy = rect(250.0, 0.0, 100.0, 100.0);
    let offscreen = rect(5000.0, 5000.0, 100.0, 100.0);
    let limits = crate::legacy::WindowLimits {
        min_width: Some(500.0),
        min_height: Some(500.0),
        min_width_known: true,
        min_height_known: true,
        ..crate::legacy::WindowLimits::unconstrained()
    };
    let mut native = NativeAnim::default();
    let decision = native.decide_for_pass(
        LogicalWindowId(26),
        proxy_effect(new_proxy, offscreen),
        Some(old_proxy),
        &command_pass_with(screen),
        limits,
        true,
        crate::legacy::LayoutChangeKind::TargetChanged,
    );
    let PresentationDecision::Begin { from, .. } = decision else {
        panic!("the unaccommodated resident proxy flies: {decision:?}");
    };
    native.began(&[begin(LogicalWindowId(26), from, new_proxy)]);
    let _ = native.pending_stand_in_flights();

    let interruption = native
        .interrupt(LogicalWindowId(26))
        .expect("a flight to interrupt");
    assert_eq!(
        interruption.target, new_proxy,
        "the visible endpoint is the proxy rect"
    );
    assert_eq!(
        interruption.landing, None,
        "a resident cover flight has no real-window landing frame: the real \
         window stays at its offscreen park"
    );
}

/// Adjudication 3's other half: a resident cover flight finishes the moment
/// the cover reaches its proxy rect — there is nothing to land, so the
/// flight retires instead of staying `Completed` forever (which would pin
/// rect convergence and ResizeRequest parking for the window).
#[test]
fn resident_cover_flight_retires_on_completion() {
    let screen = rect(0.0, 0.0, 1000.0, 800.0);
    let old_proxy = rect(0.0, 0.0, 100.0, 100.0);
    let new_proxy = rect(250.0, 0.0, 100.0, 100.0);
    let offscreen = rect(5000.0, 5000.0, 100.0, 100.0);
    let limits = crate::legacy::WindowLimits {
        min_width: Some(500.0),
        min_height: Some(500.0),
        min_width_known: true,
        min_height_known: true,
        ..crate::legacy::WindowLimits::unconstrained()
    };
    let mut native = NativeAnim::default();
    native.decide_for_pass(
        LogicalWindowId(27),
        proxy_effect(new_proxy, offscreen),
        Some(old_proxy),
        &command_pass_with(screen),
        limits,
        true,
        crate::legacy::LayoutChangeKind::TargetChanged,
    );
    native.began(&[begin(LogicalWindowId(27), old_proxy, new_proxy)]);
    let _ = native.pending_stand_in_flights();

    assert_eq!(
        native.notify_animation_completed(LogicalWindowId(27)),
        CompletionDisposition::Resident,
        "a cover flight does not queue a landing"
    );
    assert!(
        native.flight(LogicalWindowId(27)).is_none(),
        "the completed cover flight retires"
    );
    assert!(native.is_idle());
    assert_eq!(native.animated_windows().count(), 0);
}

/// The distinction is not blanket: a resident flight whose endpoint fits
/// switches identity (`Land`), and an interruption must still land the real
/// window at that container.
#[test]
fn resident_landing_flight_interruption_keeps_its_real_window_landing() {
    let screen = rect(0.0, 0.0, 1000.0, 800.0);
    let old_proxy = rect(0.0, 0.0, 100.0, 100.0);
    let container = rect(400.0, 0.0, 300.0, 300.0);
    let mut native = NativeAnim::default();
    let decision = native.decide_for_pass(
        LogicalWindowId(28),
        crate::legacy::LayoutEffect::PlaceRealWindow(container),
        Some(old_proxy),
        &command_pass_with(screen),
        crate::legacy::WindowLimits::unconstrained(),
        true,
        crate::legacy::LayoutChangeKind::TargetChanged,
    );
    let PresentationDecision::Begin { from, .. } = decision else {
        panic!("the recovered container lands the real window: {decision:?}");
    };
    native.began(&[begin(LogicalWindowId(28), from, container)]);
    let _ = native.pending_stand_in_flights();

    let interruption = native
        .interrupt(LogicalWindowId(28))
        .expect("a flight to interrupt");
    assert_eq!(
        interruption.landing,
        Some(container),
        "an accommodated endpoint still lands the real window"
    );
}
