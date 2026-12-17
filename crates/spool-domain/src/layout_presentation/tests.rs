use super::*;
use crate::{LayoutEffect, LogicalWindowId, Rect, WindowLimits, accommodates};

fn command_pass(screen: Rect) -> PassFacts {
    PassFacts {
        origin: PassOrigin::Command,
        screen_bounds: screen,
        offscreen_corner: crate::OffscreenCorner::BottomRight,
    }
}

/// The instant presentation writes every changed window, whatever the
/// pass origin and whatever the target — deciding anything else is not
/// its business.
#[test]
fn the_instant_presentation_writes_every_changed_window() {
    let mut instant = InstantPresentation;
    let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
    let targets = [
        Rect::new(100.0, 0.0, 100.0, 100.0),
        Rect::new(5000.0, 0.0, 100.0, 100.0),
    ];
    for origin in [
        PassOrigin::Command,
        PassOrigin::Reconcile,
        PassOrigin::DisplayReflow,
        PassOrigin::Background,
    ] {
        for to in targets {
            let pass = PassFacts {
                origin,
                ..command_pass(screen)
            };
            assert_eq!(
                instant.decide(
                    LogicalWindowId(1),
                    LayoutEffect::PlaceRealWindow(to),
                    Some(screen),
                    &pass,
                    WindowLimits::unconstrained(),
                    false,
                ),
                PresentationDecision::Write
            );
        }
    }
    // A park or proxy effect is its own presentation state; the instant
    // presentation writes it like anything else.
    let proxy = LayoutEffect::SnapshotProxy {
        proxy_rect: screen,
        offscreen_rect: screen,
        target_aspect_ratio: 1.0,
        best_capture_size: screen.size,
    };
    assert_eq!(
        instant.decide(
            LogicalWindowId(1),
            proxy,
            None,
            &command_pass(screen),
            WindowLimits::unconstrained(),
            false,
        ),
        PresentationDecision::Write
    );
}

/// The instant presentation has no animation state to report, advance,
/// or abandon.
#[test]
fn the_instant_presentation_has_no_animation_state() {
    let mut instant = InstantPresentation;
    assert!(instant.is_idle());
    assert!(instant.animated_windows().is_empty());
    assert!(instant.advance(200).is_empty());
    instant.began(&[PresentationBegin {
        window_id: LogicalWindowId(1),
        from: Rect::new(0.0, 0.0, 100.0, 100.0),
        to: Rect::new(200.0, 0.0, 100.0, 100.0),
    }]);
    instant.abandon(LogicalWindowId(1));
    instant.abandon_all();
    assert!(instant.is_idle(), "nothing was ever animated");
}

/// The origin policy (ticket 05, item #131): the command entries, Manual
/// Reconcile, display reflow and removal reflows may begin a new layout
/// animation; the event-driven move/resize reconcile, startup, rule moves
/// and space-switch tails keep the instant semantics of the spec's entry
/// matrix.
#[test]
fn only_animatable_origins_begin_animations() {
    assert!(PassOrigin::Command.begins_layout_animation());
    assert!(PassOrigin::Swap.begins_layout_animation());
    assert!(PassOrigin::Reconcile.begins_layout_animation());
    assert!(PassOrigin::DisplayReflow.begins_layout_animation());
    assert!(PassOrigin::WindowGone.begins_layout_animation());
    assert!(!PassOrigin::Background.begins_layout_animation());
}

/// The accommodation predicate (ADR-0044 §1, 2026-12-03 Amendment): the
/// target fits when the window's definitively-known size limits are
/// satisfiable at it — no other window's position ever participates. A
/// known minimum the target violates blocks it; an unknown limit is
/// unbounded (no fact, no block); a known finite maximum the target
/// exceeds blocks it.
#[test]
fn accommodation_asks_the_windows_own_limits_and_nothing_else() {
    let unconstrained = WindowLimits::unconstrained();
    // No known limit: every target fits, whoever else is on screen.
    assert!(accommodates(
        unconstrained,
        Rect::new(0.0, 0.0, 400.0, 300.0)
    ));
    assert!(accommodates(unconstrained, Rect::new(0.0, 0.0, 5.0, 5.0)));

    // A known minimum the target cannot satisfy: not accommodated —
    // even though the target region sits in free space.
    let min = WindowLimits {
        min_width: Some(500.0),
        min_height: Some(400.0),
        ..WindowLimits::unconstrained()
    };
    assert!(!accommodates(min, Rect::new(0.0, 0.0, 400.0, 300.0)));
    assert!(accommodates(min, Rect::new(0.0, 0.0, 500.0, 400.0)));
    assert!(accommodates(min, Rect::new(900.0, 700.0, 500.0, 400.0)));

    // Unknown minima do not project the live frame here: the judgment
    // stays unbounded rather than answering "放不下" for a shrinking
    // window (the occupancy-shaped reading the amendment removes).
    let unknown_min = WindowLimits {
        min_width_known: false,
        min_height_known: false,
        ..WindowLimits::unconstrained()
    };
    assert!(accommodates(unknown_min, Rect::new(0.0, 0.0, 5.0, 5.0)));

    // A known finite maximum the target exceeds: not accommodated.
    let max = WindowLimits::from_sizes(None, Some(crate::Size::new(300.0, 200.0)));
    assert!(!accommodates(max, Rect::new(0.0, 0.0, 400.0, 300.0)));
    assert!(accommodates(max, Rect::new(0.0, 0.0, 300.0, 200.0)));
}

/// The four branches (ADR-0044 §1, 2026-12-03 Amendment): a real window
/// whose target fits direct-writes (the owner's two ghostty exchange —
/// both targets hold each window's limits, both direct-write, no stand-in
/// ever appears); a real window whose target violates a known limit takes
/// the park path; a stand-in start keeps flying when the target does not
/// fit, and lands once it does.
#[test]
fn routing_follows_the_four_branches() {
    let fitting = Rect::new(400.0, 0.0, 400.0, 300.0);
    let too_small = Rect::new(0.0, 0.0, 100.0, 50.0);
    let min = WindowLimits {
        min_width: Some(400.0),
        min_height: Some(300.0),
        ..WindowLimits::unconstrained()
    };

    // Real start, fitting target → stand-in flight that lands (Item #196
    // ticket 03 routed every discrete change through the stand-in).
    assert_eq!(
        animation_route(
            AnimationStart::RealWindow,
            fitting,
            WindowLimits::unconstrained()
        ),
        AnimationRoute::StandInFlightWithLanding
    );
    // Real start, target violates a known minimum → resident stand-in flight.
    assert_eq!(
        animation_route(AnimationStart::RealWindow, too_small, min),
        AnimationRoute::StandInFlight
    );
    // Stand-in start, target cannot hold the window: the identity switch
    // waits — no landing.
    assert_eq!(
        animation_route(AnimationStart::StandInFlight, too_small, min),
        AnimationRoute::StandInFlight
    );
    // Stand-in start, target fits: the endpoint switches identity.
    assert_eq!(
        animation_route(
            AnimationStart::StandInFlight,
            fitting,
            WindowLimits::unconstrained()
        ),
        AnimationRoute::StandInFlightWithLanding
    );
}
