use super::*;
use std::time::Instant;

impl<D, W, G, S> EngineHost<D, W, G, S>
where
    D: EngineDesktop,
    W: WindowWriting,
    G: slat_platform_api::legacy::DiagnosticsReporting,
    S: crate::standin_host::StandInHostPort,
{
    /// Compute the real window's target rect when releasing a parked proxy
    /// (ToggleFloating Tiled→Floating or Toggle tiling off): uses the window's
    /// real/captured size centered on the stand-in's current rect, clamped to
    /// the visible display bounds when known.
    pub(in crate::engine_host) fn proxy_release_target_rect(
        &self,
        window_id: LogicalWindowId,
        proxy_rect: Rect,
        visible_frame: Option<Rect>,
    ) -> Rect {
        let real_size = self
            .standins
            .presented(window_id)
            .and_then(|presented| presented.snapshot_target)
            .map(|target| target.best_capture_size)
            .or_else(|| {
                self.spaces
                    .window_space(window_id)
                    .and_then(|space| self.spaces.layout_memory_for_space(space))
                    .and_then(|memory| memory.remembered_live_frame(window_id))
                    .map(|frame| frame.size)
            })
            .filter(|size| size.width > 0.0 && size.height > 0.0)
            .unwrap_or(proxy_rect.size);
        let centered = super::super::standins::centered_reveal(proxy_rect, real_size);
        match visible_frame {
            Some(bounds) => {
                let width = centered.size.width.min(bounds.size.width);
                let height = centered.size.height.min(bounds.size.height);
                let max_x = (bounds.origin.x + bounds.size.width - width).max(bounds.origin.x);
                let max_y = (bounds.origin.y + bounds.size.height - height).max(bounds.origin.y);
                Rect::new(
                    centered.origin.x.clamp(bounds.origin.x, max_x),
                    centered.origin.y.clamp(bounds.origin.y, max_y),
                    width,
                    height,
                )
            }
            None => centered,
        }
    }

    /// Animate a parked proxy stand-in from its current cover rect to the real
    /// window's target rect, then unpark the real window directly beneath the
    /// stand-in and fade out the stand-in on landing. Falls back to direct
    /// unpark + fade when animation is off, the Space is hidden, or no cover
    /// is presented.
    pub(in crate::engine_host) fn begin_proxy_release_animation(
        &mut self,
        window_id: LogicalWindowId,
        from: Rect,
        target: Rect,
        now: Instant,
    ) {
        let animation_enabled =
            slat_platform_api::legacy::is_layout_animation_enabled(self.spaces.config());
        let cover_present = self.standins.presented(window_id).is_some();
        let space_visible = self
            .spaces
            .window_space(window_id)
            .and_then(|space| {
                self.desktop.displays().ok().map(|displays| {
                    displays
                        .iter()
                        .any(|display| display.current_space == Some(space))
                })
            })
            .unwrap_or(false);
        if animation_enabled && cover_present && space_visible {
            self.presentation.begin_cover_flight(
                window_id,
                from,
                target,
                slat_platform_api::legacy::FlightIntent::ReleaseProxy,
            );
            self.fly_pending_stand_in_flights(now);
            self.sync_transition_parking_suppression();
            return;
        }
        self.land_proxy_release_window(window_id, target);
    }

    pub(super) fn land_proxy_release_window(
        &mut self,
        window_id: LogicalWindowId,
        target: Rect,
    ) -> bool {
        let Some(surface) = self.active_surface(window_id) else {
            self.standins.dismiss(window_id);
            self.standins.unregister_snapshot(window_id);
            return false;
        };
        let fade_out_ms = u64::from(self.spaces.config().standin_fade_out_duration_ms);
        match self.writer.write(surface, WriteIntent::unpark(target)) {
            Ok(()) => {
                let _ = self.writer.raise(surface);
                self.standins.dismiss_with_fade(window_id, fade_out_ms);
                self.standins.unregister_snapshot(window_id);
                if let Some(space) = self.spaces.window_space(window_id)
                    && let Some(memory) = self.spaces.layout_memory_mut_for_space(Some(space))
                {
                    memory.record_applied(window_id, LayoutEffect::PlaceRealWindow(target));
                    memory.record_live_frame(window_id, target);
                }
                true
            }
            Err(error) => {
                self.report_window_error(
                    "proxy release unpark refused",
                    surface,
                    error.to_string(),
                );
                false
            }
        }
    }
}
