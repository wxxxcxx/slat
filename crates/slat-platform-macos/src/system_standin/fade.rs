//! Tick-driven stand-in restore fade-out: generation-tracked opacity, no
//! AppKit animation context.

use super::presenter::SystemStandInPresenter;
use crate::identity_bridge::legacy_logical_to_surface;
use slat_platform_api::legacy::{StandIn, StandInPresenter, WindowId};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy)]
pub(super) struct FadeOut {
    pub(super) generation: u64,
    pub(super) duration: Duration,
    pub(super) started: Option<Instant>,
}

impl SystemStandInPresenter {
    /// Invalidate any fade-out in flight for `stand_in` and restore the proxy
    /// window to full opacity with pointer events enabled.
    pub(super) fn cancel_fade(&mut self, stand_in: WindowId) {
        if self.fades.remove(&stand_in).is_none() {
            return;
        }
        let Some(proxy) = self.proxies.get(stand_in) else {
            return;
        };
        let window = proxy.retained_window();
        window.setAlphaValue(1.0);
        window.setIgnoresMouseEvents(false);
    }
}

pub(super) fn dismiss_with_fade(
    presenter: &mut SystemStandInPresenter,
    stand_in: StandIn,
    duration_ms: u64,
) {
    let surface = legacy_logical_to_surface(stand_in);
    if duration_ms == 0 || !presenter.proxies.is_shown(surface) {
        presenter.dismiss(stand_in);
        return;
    }
    presenter.frame_timeline_targets.end(surface);
    presenter.next_fade_generation = presenter.next_fade_generation.wrapping_add(1).max(1);
    let generation = presenter.next_fade_generation;
    let Some(proxy) = presenter.proxies.get(surface) else {
        presenter.dismiss(stand_in);
        return;
    };
    let window = proxy.retained_window();
    presenter.proxies.mark_hidden(surface);
    window.setIgnoresMouseEvents(true);
    presenter.fades.insert(
        surface,
        FadeOut {
            generation,
            duration: Duration::from_millis(duration_ms),
            started: None,
        },
    );
}

/// Opacity for a fade at `elapsed` of `duration` (ease-out cubic).
pub(super) fn fade_alpha(elapsed: Duration, duration: Duration) -> f64 {
    if duration.is_zero() {
        return 0.0;
    }
    let progress = (elapsed.as_secs_f64() / duration.as_secs_f64()).clamp(0.0, 1.0);
    let eased = slat_platform_api::legacy::ease_out_cubic(progress);
    (1.0 - eased).clamp(0.0, 1.0)
}

/// Advance every active fade-out to `now`. The first tick after the fade
/// starts anchors its clock; each tick sets opacity directly; reaching the
/// duration orders the proxy out and restores its reusable state.
pub(super) fn advance_fades(presenter: &mut SystemStandInPresenter, now: Instant) {
    if presenter.fades.is_empty() {
        return;
    }
    let mut finished = Vec::new();
    for (&surface, fade) in presenter.fades.iter_mut() {
        let start = *fade.started.get_or_insert(now);
        let elapsed = now.saturating_duration_since(start);
        let progress = if fade.duration.is_zero() {
            1.0
        } else {
            (elapsed.as_secs_f64() / fade.duration.as_secs_f64()).clamp(0.0, 1.0)
        };
        let alpha = fade_alpha(elapsed, fade.duration);
        if let Some(proxy) = presenter.proxies.get(surface) {
            proxy.retained_window().setAlphaValue(alpha);
        }
        if progress >= 1.0 {
            finished.push((surface, fade.generation));
        }
    }
    for (surface, generation) in finished {
        if presenter.fades.get(&surface).map(|fade| fade.generation) != Some(generation) {
            continue;
        }
        presenter.fades.remove(&surface);
        if let Some(proxy) = presenter.proxies.get(surface) {
            let window = proxy.retained_window();
            window.orderOut(None);
            window.setAlphaValue(1.0);
            window.setIgnoresMouseEvents(false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fade_alpha_uses_ease_out_and_terminates_at_zero() {
        let duration = Duration::from_millis(200);
        assert_eq!(fade_alpha(Duration::ZERO, duration), 1.0);
        assert_eq!(fade_alpha(duration, duration), 0.0);
        assert!(fade_alpha(duration / 2, duration) < 0.5);
        assert_eq!(fade_alpha(Duration::from_millis(10), Duration::ZERO), 0.0);
    }
}
