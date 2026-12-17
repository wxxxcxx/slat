//! The transition one Maximize write may carry, and the visible face a covered
//! target currently occupies.

use super::super::effect::LayoutEffect;
use super::super::reconcile::LayoutMemory;
use super::super::transitions::{FrameTransition, TransitionKind, write_transition_kind};
use crate::{
    FrameAnimationSpec, LayoutConfig, LogicalWindowId, Rect, StandInPresenter, WindowLimits,
};

/// The transition one Maximize write may carry.
///
/// Maximize is a transient geometry change, not a structural one: the target
/// leaves and rejoins the visible frame, while its neighbours park and unpark.
/// Only the target may keep the application's own tween, and only when the
/// user's configuration allows animation (ADR-0044 §5), the whole move happens
/// inside one display, and the target fits the size limits Layout Memory
/// recorded — the frame conditions `NativeAnim::decide_for_pass` applies to a
/// settled direct write. Maximize reaches this policy directly instead of
/// through `NativeAnim` because it never runs a settled pass, and it always
/// originates from a command, so no `PassOrigin` gate applies. A park, a proxy,
/// a non-target window, an off-screen leg, or a disabled switch stays `Instant`
/// so the historical no-flash contract holds (ADR-0041 decision 5).
pub(super) fn maximize_transition(
    config: &LayoutConfig,
    memory: &LayoutMemory,
    window_id: LogicalWindowId,
    from: Option<Rect>,
    to: Rect,
    screen_bounds: Rect,
    on_screen_leg: bool,
) -> FrameTransition {
    // The one config interpreter (see `FrameAnimationSpec::from_layout_config`):
    // Maximize asks the same question the engine's presentation choice asks,
    // so "animation off" cannot mean two different things (Item #165).
    let animation_enabled =
        config.window_frame_animation && FrameAnimationSpec::from_layout_config(config).is_some();
    // A remembered leg is not proof the window is still there: the user may
    // have moved it since the last pass. The live frame Layout Memory recorded
    // is the newer fact, so it must be on screen too.
    let remembered_live_on_screen = memory
        .window_facts(window_id)
        .and_then(|facts| facts.live_frame)
        .is_none_or(|frame| crate::frame_is_visible(frame, &[screen_bounds]));
    let fits = crate::accommodates(
        memory
            .known_limits(window_id)
            .unwrap_or_else(WindowLimits::unconstrained),
        to,
    );
    let intended = if on_screen_leg && animation_enabled && remembered_live_on_screen && fits {
        TransitionKind::Animated
    } else {
        TransitionKind::Instant
    };
    // The shared off-screen rule (ADR-0044 §1/§5): a park leg and an unpack
    // landing are `Instant` however this policy answered, so a park can never
    // tween across the display edge.
    FrameTransition {
        from,
        to,
        kind: write_transition_kind(intended, from, to, screen_bounds),
    }
}

/// The visible face a covered Maximize target currently occupies: the
/// remembered proxy rect, else the cover window's own frame. `None` means the
/// record holds only a park (no cover was ever presented at a known rect), so
/// the ordinary placement write is the whole episode.
pub(super) fn cover_visible_frame(
    last_applied: Option<LayoutEffect>,
    window_id: LogicalWindowId,
    standins: &dyn StandInPresenter,
) -> Option<Rect> {
    match last_applied {
        Some(LayoutEffect::SnapshotProxy { proxy_rect, .. }) => Some(proxy_rect),
        _ => standins.stand_in_window_frame(window_id),
    }
}
