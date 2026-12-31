use super::presenter::SystemInteraction;
use crate::overlay::{AffinityVerdict, OverlayWindow, visible_space_set, window_spaces};
use slat_platform_api::legacy::{
    DiagnosticEvent, DiagnosticLevel, DisplayAndSpaceReading, Rect, SpaceId,
};
use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

impl SystemInteraction {
    /// A failed feedback window must be visible in diagnostics instead of
    /// silently leaving the Outlines out of the picture.
    pub(super) fn record_overlay_failure(&mut self, space: SpaceId, error: String) {
        if let Some(diagnostics) = &self.diagnostics {
            let mut fields = BTreeMap::new();
            fields.insert("space".into(), space.0.to_string());
            fields.insert("reason".into(), error.clone());
            diagnostics.report(DiagnosticEvent::new(
                DiagnosticLevel::Error,
                "interaction overlay unavailable",
                fields,
                BTreeMap::new(),
            ));
        }
        self.last_error = Some(error);
    }

    pub(super) fn report_overlay_memory(
        &self,
        message: &str,
        space: SpaceId,
        overlay: &OverlayWindow,
        include_overlay: bool,
    ) {
        let Some(diagnostics) = &self.diagnostics else {
            return;
        };
        let per_overlay = overlay.estimated_surface_bytes();
        let remaining = self
            .overlays
            .values()
            .map(OverlayWindow::estimated_surface_bytes)
            .sum::<u64>();
        let (count, total) = if include_overlay {
            (self.overlays.len() + 1, remaining + per_overlay)
        } else {
            (self.overlays.len(), remaining)
        };
        let mut fields = BTreeMap::new();
        fields.insert("space".into(), space.0.to_string());
        fields.insert("overlayEstimatedBytes".into(), per_overlay.to_string());
        fields.insert("overlayCount".into(), count.to_string());
        fields.insert("estimatedTotalBytes".into(), total.to_string());
        if let Some(footprint) = self.resident_memory_bytes() {
            fields.insert("residentFootprintBytes".into(), footprint.to_string());
        }
        diagnostics.report(DiagnosticEvent::new(
            DiagnosticLevel::Notice,
            message,
            fields,
            BTreeMap::new(),
        ));
    }

    /// The Space's owner display frame and whether a display currently shows
    /// the Space.
    ///
    /// Overlay creation is a Visible Space path: a Space no display currently
    /// shows has no owner, so it never gets a window from a background
    /// reconcile. Resolving on every pass also moves the overlay and
    /// recomputes its decoration frames when the display topology or
    /// resolution changes.
    ///
    /// `None` for visibility means the inventory was unreadable: the existing
    /// frame is kept, but no new Space binding is created from doubt.
    fn overlay_context(&self, space: SpaceId) -> Option<(Rect, Option<bool>)> {
        let displays = crate::system_desktop::SystemDesktop::new().displays().ok();
        let visible = displays
            .as_deref()
            .and_then(visible_space_set)
            .map(|spaces| spaces.contains(&space));
        if let Some(display) = displays
            .as_deref()
            .and_then(|displays| slat_platform_api::legacy::owner_display(displays, space))
            // The ownership rule also names a display for a background Space;
            // overlay creation is a Visible Space path, so the owner is only
            // used while it is actually showing this Space.
            .filter(|display| display.current_space == Some(space))
        {
            return Some((display.frame, visible));
        }
        // A transient inventory failure must not freeze an existing overlay
        // on its old frame: keep its frame and let the caller re-layout.
        self.overlays
            .get(&space)
            .map(|overlay| (overlay.display_frame(), visible))
    }

    pub(super) fn ensure_overlay(&mut self, space: SpaceId) -> Option<&mut OverlayWindow> {
        let (display_frame, visible) = self.overlay_context(space)?;
        let now = Instant::now();
        {
            let affinity = self.affinity.entry(space).or_default();
            affinity.observe(visible);
            if affinity.is_abandoned()
                && !affinity.abandon_retry_due(now)
                && !self.overlays.contains_key(&space)
            {
                // Every binding attempt landed on another Space. Leave the
                // overlay absent instead of creating windows that must not
                // draw; the next visibility flip retries.
                return None;
            }
        }
        if !self.overlays.contains_key(&space) {
            match OverlayWindow::new_with_handles(
                self.marker,
                display_frame,
                self.presentation,
                self.handles_enabled,
            ) {
                Ok(overlay) => {
                    self.report_overlay_memory(
                        "interaction overlay resident",
                        space,
                        &overlay,
                        true,
                    );
                    self.overlays.insert(space, overlay);
                }
                Err(error) => {
                    self.record_overlay_failure(space, error);
                    return None;
                }
            }
        }
        if let Some(overlay) = self.overlays.get_mut(&space)
            && overlay.display_frame() != display_frame
            && let Err(error) = overlay.set_display_frame(display_frame)
        {
            self.record_overlay_failure(space, error);
            return None;
        }
        self.apply_overlay_affinity(space, visible, now);
        self.overlays.get_mut(&space)
    }

    /// Order the overlay in only while its own Space is visible, and verify
    /// the binding once the WindowServer has had time to commit it. A window
    /// reported on another Space is retired instead of reused, because
    /// re-ordering never rebinds it (ADR-0024).
    fn apply_overlay_affinity(&mut self, space: SpaceId, visible: Option<bool>, now: Instant) {
        let Some(overlay) = self.overlays.get_mut(&space) else {
            return;
        };
        let window_number = overlay.window_number();
        let rebind = {
            let affinity = self.affinity.entry(space).or_default();
            if affinity.must_order_out(visible) {
                overlay.order_out();
                affinity.mark_ordered_out();
            }
            if affinity.may_order_in(visible, now) {
                overlay.order_in();
                affinity.mark_ordered_in(now);
            }
            if !affinity.should_check(now) {
                return;
            }
            let Some(spaces) = window_spaces(window_number) else {
                return;
            };
            match affinity.resolve(spaces.contains(&space), now) {
                AffinityVerdict::Bound => false,
                AffinityVerdict::Misbound | AffinityVerdict::Abandoned => {
                    affinity.mark_ordered_out();
                    true
                }
            }
        };
        if rebind && let Some(retired) = self.overlays.remove(&space) {
            retired.order_out();
            self.report_overlay_memory(
                "interaction overlay rebuilt after a Space mismatch",
                space,
                &retired,
                false,
            );
        }
    }

    /// Tick-driven affinity verification/retry for resident overlays.
    pub(super) fn advance_overlay_affinity(&mut self, now: Instant) {
        let due: Vec<SpaceId> = self
            .affinity
            .iter()
            .filter(|(_, affinity)| {
                affinity
                    .next_deadline()
                    .is_some_and(|deadline| now >= deadline)
            })
            .map(|(space, _)| *space)
            .collect();
        for space in due {
            let Some(window_number) = self.overlays.get(&space).map(|o| o.window_number()) else {
                if self
                    .affinity
                    .get(&space)
                    .is_some_and(|a| a.abandon_retry_due(now))
                {
                    let _ = self.ensure_overlay(space);
                }
                continue;
            };
            let rebind = self.affinity.get_mut(&space).is_some_and(|affinity| {
                if !affinity.should_check(now) {
                    return false;
                }
                let Some(spaces) = window_spaces(window_number) else {
                    return false;
                };
                matches!(
                    affinity.resolve(spaces.contains(&space), now),
                    AffinityVerdict::Misbound | AffinityVerdict::Abandoned
                )
            });
            if rebind && let Some(retired) = self.overlays.remove(&space) {
                retired.order_out();
                self.report_overlay_memory(
                    "interaction overlay rebuilt after a Space mismatch",
                    space,
                    &retired,
                    false,
                );
                if let Some(affinity) = self.affinity.get_mut(&space) {
                    affinity.mark_ordered_out();
                }
            }
        }
    }

    /// Retire every overlay whose Space is not in `spaces`. The Underlay owns
    /// Retire every overlay whose Space is not in `spaces`. The Underlay owns
    /// the resident handle panels; this only drops the transient feedback
    /// window.
    pub fn retain_overlay_spaces(&mut self, spaces: &BTreeSet<SpaceId>) {
        let retired: Vec<_> = self
            .overlays
            .keys()
            .filter(|space| !spaces.contains(space))
            .copied()
            .collect();
        for space in retired {
            if let Some(overlay) = self.overlays.remove(&space) {
                self.report_overlay_memory("interaction overlay retired", space, &overlay, false);
                overlay.order_out();
            }
            self.affinity.remove(&space);
        }
    }
}
