//! The interruption classes of the Frame Animation timeline (ADR-0046 §3,
//! Item #155).
//!
//! Split out of the parent module so the file stays inside the repository's
//! production length limit; it is one `EngineHost` impl: what each
//! interruption class does with the timelines and with the flights they were
//! driving. Both sides of every seam stop together — a cover left flying after
//! the real windows dropped their timelines would be the very drift Item #155
//! removes.

use super::*;

impl<D, W, G> EngineHost<D, W, G>
where
    D: EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    /// Drop one window's timeline (an interruption class that owes one window).
    pub(in crate::engine_host) fn forget_frame_animation(&mut self, window_id: WindowId) {
        let Some(animation) = self.frame_animator.animations.remove(&window_id) else {
            return;
        };
        // An interrupted timeline must not leave the application's own
        // animation turned off (Item #166).
        self.writer.end_frame_timeline(window_id);
        if let (Some(logical), Some(memory)) = (
            self.logical_for_surface(window_id),
            self.spaces.layout_memory_mut_for_space(animation.space_id),
        ) {
            memory.clear_animation_guard(logical);
        }
    }

    /// Release every in-flight timeline without a diagnostic (the shutdown
    /// path): each target application gets its own frame animation back before
    /// the process leaves (Item #166).
    pub(in crate::engine_host) fn stop_all_frame_timelines(&mut self) {
        let windows: Vec<WindowId> = self.frame_animator.animations.keys().copied().collect();
        for window_id in windows {
            self.forget_frame_animation(window_id);
        }
    }

    /// Drop every in-flight timeline (the interruption classes that owe no
    /// window). `reason` names the class in diagnostics; each stopped window
    /// is reported once so the stop is visible rather than silent.
    pub(in crate::engine_host) fn cancel_frame_animations(&mut self, reason: &str) {
        if self.frame_animator.is_empty() {
            return;
        }
        // Both sides of a seam stop together: a cover left flying after the
        // real windows dropped their timelines would be the very drift this
        // ticket removes.
        self.cancel_stand_in_frame_animations(reason);
        let windows: Vec<WindowId> = self.frame_animator.animations.keys().copied().collect();
        for window_id in &windows {
            let mut fields = BTreeMap::new();
            fields.insert("window".into(), window_id.0.to_string());
            fields.insert("reason".into(), reason.to_string());
            self.desktop_diagnostics.report(DiagnosticEvent::new(
                DiagnosticLevel::Notice,
                "frame animation stopped",
                fields,
                BTreeMap::new(),
            ));
        }
        for window_id in windows {
            self.forget_frame_animation(window_id);
        }
    }

    /// A gesture takes the frames over: stop both sides of every seam and let
    /// each flight *land* at its newest target (Item #155: drag start is an
    /// interruption class, "stop and settle").
    ///
    /// The distinction against [`Self::cancel_frame_animations`] is the
    /// flight, not the timeline: the stop above leaves a flight whose
    /// timeline just vanished waiting for a completion that can never come
    /// (nothing is moving the cover any more), so every stopped window gets
    /// one completion and the next loop boundary lands it. That is also why a
    /// gesture started elsewhere must not abandon the flights it does not own
    /// (ADR-0044 §6): they land on their own targets, they are never taken
    /// over.
    pub(in crate::engine_host) fn settle_frame_animations_for_gesture(&mut self, reason: &str) {
        if self.frame_animator.is_empty() {
            return;
        }
        let mut windows: BTreeSet<LogicalWindowId> =
            self.frame_animator.stand_ins.keys().copied().collect();
        for surface in self.frame_animator.animations.keys().copied() {
            if let Some(logical) = self.logical_for_surface(surface) {
                windows.insert(logical);
            }
        }
        self.cancel_frame_animations(reason);
        for window_id in windows {
            self.presentation.notify_animation_completed(window_id);
        }
    }

    /// Drop every timeline whose window is not on a Visible Space. An
    /// unreadable display inventory cannot vouch for any Space, so every
    /// timeline is dropped.
    pub(in crate::engine_host) fn cancel_frame_animations_outside_visible_spaces(&mut self) {
        match self.visible_spaces() {
            Ok(visible) => {
                let visible = visible.into_iter().map(|(space, _)| space).collect();
                self.retain_frame_animations_in_visible_spaces(&visible);
            }
            Err(_) => self.cancel_frame_animations("visible spaces unreadable"),
        }
    }

    pub(in crate::engine_host) fn retain_frame_animations_in_visible_spaces(
        &mut self,
        visible_space_ids: &BTreeSet<SpaceId>,
    ) {
        self.retain_stand_in_animations_in_visible_spaces(visible_space_ids);
        let dropped: Vec<WindowId> = self
            .frame_animator
            .animations
            .iter()
            .filter(|(_, animation)| {
                !animation
                    .space_id
                    .is_some_and(|space| visible_space_ids.contains(&space))
            })
            .map(|(window_id, _)| *window_id)
            .collect();
        for window_id in dropped {
            self.forget_frame_animation(window_id);
        }
    }

    /// Drop the timelines and degradation episodes of windows that left
    /// management (`keep` is the set the reconcile still manages).
    pub(in crate::engine_host) fn retain_frame_animations_for_kept_windows(
        &mut self,
        keep: &BTreeSet<LogicalWindowId>,
    ) {
        self.retain_stand_in_animations_for_kept_windows(keep);
        let dropped: Vec<WindowId> = self
            .frame_animator
            .animations
            .keys()
            .copied()
            .filter(|surface| {
                !self
                    .logical_for_surface(*surface)
                    .is_some_and(|logical| keep.contains(&logical))
            })
            .collect();
        for window_id in dropped {
            self.forget_frame_animation(window_id);
        }
        // A window that left management forgets its degradation episode too,
        // so a later window reusing the same id cannot inherit a stale dedupe
        // entry.
        let surface_keep = keep
            .iter()
            .filter_map(|logical| self.active_surface(*logical))
            .collect();
        self.frame_animator.retain_degradations(&surface_keep);
    }
}
