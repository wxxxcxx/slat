//! Snapshot-worker event draining and live-fact landing settlement.

use super::host::StandInHost;
use super::parking_lease::{ParkingSuppressionOwner, ResizeParkingDecision};
use slat_platform_api::legacy::{
    DiagnosticEvent, DiagnosticLevel, LogicalWindowId, Rect, StandInContent, StandInLanding,
    StandInLandingFacts, StandInWrite, WindowId, WriteIntent, stand_in_landing,
};
use slat_platform_api::{ResizeCompletion, SnapshotWorkerEvent};
use std::collections::BTreeMap;

impl StandInHost {
    pub fn drain_events(&mut self) {
        let logical_by_surface = &self.logical_by_surface;
        let events = self
            .snapshots
            .drain_matching_events(|surface| Self::lookup_logical(logical_by_surface, surface));
        for (logical, surface, generation, event) in events {
            if let SnapshotWorkerEvent::ResizeRequest { frame, .. } = event {
                self.handle_resize_request(logical, surface, generation, frame);
                continue;
            }
            let presented = self.presented_rects.get(&logical).copied();
            match event {
                SnapshotWorkerEvent::ResizeRequest { .. } => unreachable!(),
                SnapshotWorkerEvent::Ready { screenshot, .. } => {
                    self.handle_snapshot_ready(logical, surface, presented, screenshot);
                }
                SnapshotWorkerEvent::PermissionDenied { .. } => {
                    self.capture_failed(logical, surface, presented, "permissionDenied");
                }
                SnapshotWorkerEvent::Unavailable { .. } => {
                    self.capture_failed(logical, surface, presented, "unavailable");
                }
            }
        }
    }

    fn handle_resize_request(
        &mut self,
        logical: LogicalWindowId,
        surface: WindowId,
        generation: u64,
        frame: Rect,
    ) {
        if !self.snapshots.is_visible(logical) {
            self.snapshots
                .resize_completed(surface, generation, ResizeCompletion::Deferred);
            return;
        }
        let completion = match self.parking_leases.decide_resize_parking(logical) {
            ResizeParkingDecision::DeferForTransition => {
                let mut fields = BTreeMap::new();
                fields.insert("window".into(), surface.0.to_string());
                fields.insert("reason".into(), "layoutTransition".into());
                self.diagnostics.report(DiagnosticEvent::new(
                    DiagnosticLevel::Notice,
                    "stand-in resize parking suppressed during layout transition",
                    fields,
                    BTreeMap::new(),
                ));
                ResizeCompletion::Deferred
            }
            ResizeParkingDecision::DeferSilently => ResizeCompletion::Deferred,
            ResizeParkingDecision::Allow => match self
                .writer
                .write(surface, WriteIntent::park_interactive(frame))
            {
                Ok(()) => ResizeCompletion::Completed,
                Err(error) => ResizeCompletion::Refused(error.to_string()),
            },
        };
        self.snapshots
            .resize_completed(surface, generation, completion);
    }

    fn handle_snapshot_ready(
        &mut self,
        logical: LogicalWindowId,
        surface: WindowId,
        presented: Option<Rect>,
        screenshot: slat_platform_api::legacy::WindowScreenshot,
    ) {
        if !screenshot.has_visible_content() {
            if self.snapshots.note_blank_frame(logical) {
                let message = if self.snapshots.has_cached_screenshot(logical) {
                    "stand-in capture returned blank frame; keeping last snapshot"
                } else {
                    "stand-in capture returned blank frame; skipping initial write"
                };
                let mut fields = BTreeMap::new();
                fields.insert("window".into(), surface.0.to_string());
                fields.insert("reason".into(), "blank or fully transparent frame".into());
                self.diagnostics.report(DiagnosticEvent::new(
                    DiagnosticLevel::Notice,
                    message,
                    fields,
                    BTreeMap::new(),
                ));
            }
            return;
        }
        self.snapshots.clear_diagnostics_for(logical);
        let had_cached = self.snapshots.cache_screenshot(logical, screenshot.clone());
        let skip_mid_flight_swap = had_cached
            && self
                .parking_leases
                .has_owner(ParkingSuppressionOwner::Transition, logical);
        if !skip_mid_flight_swap && let Some(rect) = presented {
            self.presenter
                .present(logical, rect, StandInContent::Snapshot(Some(screenshot)));
        }
    }

    /// Settle a finished presentation from live facts (ADR-0038 §5).
    ///
    /// `Hide` withdraws the cover; `KeepShown` leaves it up because the real
    /// window cannot be shown at the target (or that cannot be proven).
    pub fn settle_landing(
        &mut self,
        logical: LogicalWindowId,
        write: StandInWrite,
        target_override: Option<Rect>,
    ) -> StandInLanding {
        let Some(rect) = self.presented_rects.get(&logical).copied() else {
            return StandInLanding::Hide;
        };
        let target = target_override.unwrap_or(rect);
        let Some(surface) = self.surface_for(logical) else {
            self.forget_presentation(logical);
            self.presenter.settle(logical, StandInLanding::Hide);
            return StandInLanding::Hide;
        };
        let live = self.window_reading.live_window(surface).ok().flatten();
        let window_spaces = match self.display_reading.spaces_of_window(surface) {
            Ok(Some(spaces)) => Some(spaces),
            Ok(None) | Err(_) => None,
        };
        let displays = self.display_reading.displays().ok();
        let landing = stand_in_landing(&StandInLandingFacts {
            live: live.as_ref(),
            target,
            window_spaces: window_spaces.as_deref(),
            displays: displays.as_deref(),
            write,
        });
        if landing == StandInLanding::Hide {
            self.forget_presentation(logical);
            let fade_out_ms = self.standin_fade_out_duration_ms;
            if fade_out_ms > 0 {
                self.presenter
                    .dismiss_with_fade(logical, u64::from(fade_out_ms));
            } else {
                self.presenter.dismiss(logical);
            }
        } else {
            self.presenter.settle(logical, landing);
        }
        landing
    }

    fn capture_failed(
        &mut self,
        logical: LogicalWindowId,
        surface: WindowId,
        presented: Option<Rect>,
        reason: &str,
    ) {
        let mut fields = BTreeMap::new();
        fields.insert("window".into(), surface.0.to_string());
        fields.insert("reason".into(), reason.into());
        if !self.snapshots.note_capture_failure(logical) {
            return;
        }
        let message = if self.snapshots.has_cached_screenshot(logical) {
            "stand-in capture failed; keeping last snapshot"
        } else if presented.is_some() {
            "stand-in capture failed with no cached snapshot"
        } else {
            "stand-in capture failed with no presented stand-in"
        };
        self.diagnostics.report(DiagnosticEvent::new(
            DiagnosticLevel::Notice,
            message,
            fields,
            BTreeMap::new(),
        ));
    }
}
