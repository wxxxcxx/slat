//! `LayoutPresentation` and `InterruptibleLayoutPresentation` implementations
//! for [`NativeAnim`], replacing the former pass-through `CompositePresentation`.

use super::flights::NativeAnim;
use super::types::{FlightIntent, FlightState};
use crate::legacy::layout::LayoutEffect;
use crate::legacy::layout_presentation::{
    CompletionDisposition, LandingRequest, LayoutChangeKind, LayoutPresentation, PassFacts,
    PresentationBegin, PresentationDecision, StandInFlight,
};
use crate::legacy::presentation::FrameAnimationSpec;
use crate::legacy::{
    InterruptibleLayoutPresentation, LogicalWindowId, Rect, TransitionInterruption, WindowLimits,
};
use std::collections::BTreeSet;
use std::time::Instant;

impl LayoutPresentation for NativeAnim {
    fn decide(
        &mut self,
        window_id: LogicalWindowId,
        effect: LayoutEffect,
        from: Option<Rect>,
        pass: &PassFacts,
        limits: WindowLimits,
        resident_proxy: bool,
        change_kind: LayoutChangeKind,
    ) -> PresentationDecision {
        self.decide_for_pass(
            window_id,
            effect,
            from,
            pass,
            limits,
            resident_proxy,
            change_kind,
        )
    }

    fn began(&mut self, begins: &[PresentationBegin]) {
        NativeAnim::began(self, begins);
    }

    fn animated_windows(&self) -> BTreeSet<LogicalWindowId> {
        NativeAnim::animated_windows(self).collect()
    }

    fn release_proxy_windows(&self) -> BTreeSet<LogicalWindowId> {
        NativeAnim::release_proxy_windows(self).collect()
    }

    fn is_idle(&self) -> bool {
        NativeAnim::is_idle(self)
    }

    fn next_landing(&mut self) -> Option<LandingRequest> {
        NativeAnim::next_landing(self)
    }

    fn abandon(&mut self, window_id: LogicalWindowId) {
        NativeAnim::abandon(self, window_id);
    }

    fn abandon_all(&mut self) {
        NativeAnim::abandon_all(self);
    }

    fn begin_cover_flight(
        &mut self,
        window_id: LogicalWindowId,
        from: Rect,
        target: Rect,
        intent: FlightIntent,
    ) {
        NativeAnim::begin_cover_flight(self, window_id, from, target, intent);
    }

    fn begin_cover_flight_with_opacity(
        &mut self,
        window_id: LogicalWindowId,
        from: Rect,
        target: Rect,
        intent: FlightIntent,
        opacity: Option<(f64, f64)>,
    ) {
        NativeAnim::begin_cover_flight_with_opacity(self, window_id, from, target, intent, opacity);
    }

    fn pending_stand_in_flights(&mut self) -> Vec<StandInFlight> {
        NativeAnim::pending_stand_in_flights(self)
    }

    fn notify_animation_completed(&mut self, window_id: LogicalWindowId) -> CompletionDisposition {
        NativeAnim::notify_animation_completed(self, window_id)
    }

    fn notify_landing_outcome(&mut self, window_id: LogicalWindowId, landed: bool) {
        NativeAnim::notify_landing_outcome(self, window_id, landed);
    }

    fn record_flight_takeoff(
        &mut self,
        window_id: LogicalWindowId,
        from: Rect,
        to: Rect,
        start: Instant,
    ) -> bool {
        NativeAnim::record_flight_takeoff(self, window_id, from, to, start)
    }

    fn flight_last_written(&self, window_id: LogicalWindowId) -> Option<Rect> {
        NativeAnim::flight_last_written(self, window_id)
    }

    fn flight_state(&self, window_id: LogicalWindowId) -> Option<FlightState> {
        NativeAnim::flight(self, window_id)
    }

    fn due_stand_in_flights(
        &self,
        spec: &FrameAnimationSpec,
        now: Instant,
    ) -> Vec<(LogicalWindowId, Rect)> {
        NativeAnim::due_stand_in_flights(self, spec, now)
    }

    fn stand_in_sample_at(
        &self,
        window_id: LogicalWindowId,
        spec: &FrameAnimationSpec,
        now: Instant,
    ) -> Option<(Rect, Option<f64>)> {
        NativeAnim::flight_sample_at(self, window_id, spec, now)
    }

    fn has_active_stand_in_flight(&self, window_id: LogicalWindowId) -> bool {
        NativeAnim::has_active_stand_in_flight(self, window_id)
    }

    fn active_stand_in_flights(&self) -> Vec<LogicalWindowId> {
        NativeAnim::active_stand_in_flights(self)
    }

    fn record_flight_landed_frame(&mut self, window_id: LogicalWindowId, frame: Rect) {
        NativeAnim::record_flight_landed_frame(self, window_id, frame);
    }

    fn clear_flight_timeline(&mut self, window_id: LogicalWindowId) -> bool {
        NativeAnim::clear_flight_timeline(self, window_id)
    }
}

impl InterruptibleLayoutPresentation for NativeAnim {
    fn interrupt(&mut self, window_id: LogicalWindowId) -> Option<TransitionInterruption> {
        NativeAnim::interrupt(self, window_id)
    }
}
