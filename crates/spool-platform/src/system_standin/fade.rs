//! Stand-in restore fade-out: generation-tracked opacity animation.

use super::presenter::SystemStandInPresenter;
use crate::identity_bridge::legacy_logical_to_surface;
use block2::RcBlock;
use objc2_app_kit::{NSAnimatablePropertyContainer, NSAnimationContext, NSWindow};
use objc2_quartz_core::{CAMediaTimingFunction, kCAMediaTimingFunctionEaseOut};
use spool_domain::{StandIn, StandInPresenter, WindowId};
use std::ptr::NonNull;
use std::rc::Rc;

impl SystemStandInPresenter {
    /// Invalidate any fade-out in flight for `stand_in` and restore the proxy
    /// window to full opacity with pointer events enabled. Runs AppKit work
    /// only when a fade was actually active.
    pub(super) fn cancel_fade(&mut self, stand_in: WindowId) {
        if self
            .fade_generations
            .borrow_mut()
            .remove(&stand_in)
            .is_none()
        {
            return;
        }
        let Some(proxy) = self.proxies.get(stand_in) else {
            return;
        };
        let window = proxy.retained_window();
        let cancel_window = window.clone();
        NSAnimationContext::runAnimationGroup(&RcBlock::new(
            move |context: NonNull<NSAnimationContext>| {
                let context = unsafe { context.as_ref() };
                context.setDuration(0.0);
                context.setAllowsImplicitAnimation(false);
                cancel_window.animator().setAlphaValue(1.0);
            },
        ));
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
    presenter
        .fade_generations
        .borrow_mut()
        .insert(surface, generation);
    let Some(proxy) = presenter.proxies.get(surface) else {
        presenter.dismiss(stand_in);
        return;
    };
    let window = proxy.retained_window();
    presenter.proxies.mark_hidden(surface);
    window.setIgnoresMouseEvents(true);
    let timing = unsafe { CAMediaTimingFunction::functionWithName(kCAMediaTimingFunctionEaseOut) };
    let duration = duration_ms as f64 / 1000.0;
    let fade_window: objc2::rc::Retained<NSWindow> = window.clone();
    let completion_window = window;
    let generations = Rc::clone(&presenter.fade_generations);
    let completion = RcBlock::new(move || {
        if generations.borrow().get(&surface) != Some(&generation) {
            return;
        }
        generations.borrow_mut().remove(&surface);
        completion_window.orderOut(None);
        completion_window.setAlphaValue(1.0);
        completion_window.setIgnoresMouseEvents(false);
    });
    NSAnimationContext::runAnimationGroup_completionHandler(
        &RcBlock::new(move |context: NonNull<NSAnimationContext>| {
            let context = unsafe { context.as_ref() };
            context.setDuration(duration);
            context.setTimingFunction(Some(&timing));
            context.setAllowsImplicitAnimation(true);
            fade_window.animator().setAlphaValue(0.0);
        }),
        Some(&completion),
    );
}
