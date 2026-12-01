use super::*;
use crate::{LayoutEffect, Rect, WindowId};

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
                    WindowId(1),
                    LayoutEffect::PlaceRealWindow(to),
                    Some(screen),
                    &pass,
                    &PresentFrames::default(),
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
            WindowId(1),
            proxy,
            None,
            &command_pass(screen),
            &PresentFrames::default(),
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
        window_id: WindowId(1),
        from: Rect::new(0.0, 0.0, 100.0, 100.0),
        to: Rect::new(200.0, 0.0, 100.0, 100.0),
    }]);
    instant.abandon(WindowId(1));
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

fn present(frames: &[(WindowId, Rect)]) -> PresentFrames {
    frames.iter().copied().collect()
}

/// ADR-0044 §1: a target is accommodated when no other still-present
/// window's current frame intersects it. The window's own frame never
/// blocks it, and touching edges do not overlap.
#[test]
fn containment_ignores_the_window_itself_and_touching_edges() {
    let a = Rect::new(0.0, 0.0, 400.0, 300.0);
    let b = Rect::new(400.0, 0.0, 400.0, 300.0);
    let frames = present(&[(WindowId(1), a), (WindowId(2), b)]);
    // Window 1 grows to exactly window 2's left edge: accommodated.
    assert!(frames.accommodates(Rect::new(0.0, 0.0, 400.0, 300.0), WindowId(1)));
    // Window 1 grows one pixel into window 2: not accommodated.
    assert!(!frames.accommodates(Rect::new(0.0, 0.0, 401.0, 300.0), WindowId(1)));
    // A window with no frames present at all is always accommodated.
    assert!(PresentFrames::default().accommodates(a, WindowId(1)));
}

/// The four branches (ADR-0044 §1): a swap target is occupied → park
/// path; a survivor's vacated region is free → direct write; a stand-in
/// retarget stays stand-in while occupied, and lands once free.
#[test]
fn routing_follows_the_four_branches() {
    let a = Rect::new(0.0, 0.0, 400.0, 300.0);
    let b = Rect::new(400.0, 0.0, 400.0, 300.0);
    let frames = present(&[(WindowId(1), a), (WindowId(2), b)]);

    // Swap: window 1's target is window 2's current frame → park path.
    assert_eq!(
        animation_route(AnimationStart::RealWindow, b, &frames, WindowId(1)),
        AnimationRoute::ParkPath
    );
    // Survivor refill: window 3 moves into window 1's vacated region
    // once window 1 leaves the screen (no longer present) → direct
    // write.
    let vacated = present(&[(WindowId(2), b)]);
    assert_eq!(
        animation_route(AnimationStart::RealWindow, a, &vacated, WindowId(3)),
        AnimationRoute::DirectWrite
    );
    // Stand-in retarget while the target region is occupied: the
    // identity switch waits — no landing.
    assert_eq!(
        animation_route(AnimationStart::StandInFlight, b, &frames, WindowId(1)),
        AnimationRoute::StandInFlight
    );
    // Stand-in retarget once the region is free: the endpoint switches
    // identity.
    assert_eq!(
        animation_route(AnimationStart::StandInFlight, a, &vacated, WindowId(1)),
        AnimationRoute::StandInFlightWithLanding
    );
}

/// A parked real window reads back at its offscreen anchor, so it never
/// blocks an on-screen target: present frames carry whatever the pass
/// saw, and the caller gathers them from the diff (visible entries
/// only).
#[test]
fn parked_windows_do_not_block_on_screen_targets() {
    let parked = Rect::new(-2000.0, -2000.0, 400.0, 300.0);
    let frames = present(&[(WindowId(1), parked)]);
    assert!(frames.accommodates(Rect::new(0.0, 0.0, 400.0, 300.0), WindowId(2)));
}
