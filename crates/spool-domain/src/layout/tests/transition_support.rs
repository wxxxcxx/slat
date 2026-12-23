use crate::layout::{FrameTransition, LayoutEffect, LayoutWindowReason, TransitionKind};
use crate::{
    AnimationRoute, AnimationTick, LayoutPresentation, LogicalWindowId, NativeAnim,
    OffscreenCorner, PassFacts, PassOrigin, PresentationBegin, PresentationDecision, Rect,
    WindowLimits,
};
use std::collections::{BTreeMap, HashMap};

/// A hand-built preview entry for the decision-level tests below.
pub(super) fn write_entry(
    window_id: LogicalWindowId,
    from: Option<Rect>,
    to: Rect,
) -> crate::layout::SettledPreviewEntry {
    crate::layout::SettledPreviewEntry {
        window_id,
        effect: LayoutEffect::PlaceRealWindow(to),
        transition: FrameTransition {
            from,
            to,
            kind: TransitionKind::Instant,
        },
        changed: true,
        had_previous: true,
        action: crate::layout::SettledDiffAction::Write {
            title: None,
            reason: LayoutWindowReason::TargetChanged,
            mismatch_retry: None,
            axes: crate::WriteAxes::Full,
        },
    }
}

pub(super) fn hand_preview(
    entries: Vec<crate::layout::SettledPreviewEntry>,
) -> crate::layout::SettledPreview {
    crate::layout::SettledPreview {
        layouts: HashMap::new(),
        entries,
        fact_read_errors: 0,
    }
}

/// A hand-built interactive entry for the decision-level tests below.
pub(super) fn interactive_entry(
    window_id: LogicalWindowId,
    from: Option<Rect>,
    to: Rect,
) -> crate::layout::InteractivePreviewEntry {
    crate::layout::InteractivePreviewEntry {
        window_id,
        effect: LayoutEffect::PlaceRealWindow(to),
        transition: FrameTransition {
            from,
            to,
            kind: TransitionKind::Instant,
        },
        changed: true,
        had_previous: true,
    }
}

pub(super) fn interactive_preview(
    entries: Vec<crate::layout::InteractivePreviewEntry>,
) -> crate::layout::InteractivePreview {
    crate::layout::InteractivePreview {
        layouts: HashMap::new(),
        entries,
    }
}

/// A presentation for the decision-level tests: the production decision body
/// (`NativeAnim::decide_for_pass`) over hand-seeded flights — the state the
/// daemon's composite presentation carries when a pass finds windows
/// mid-flight. `window_frame_animation` is on; the flight paths are what
/// these tests assert.
pub(super) struct ScriptedPresentation {
    native: NativeAnim,
}

impl LayoutPresentation for ScriptedPresentation {
    fn decide(
        &mut self,
        window_id: LogicalWindowId,
        effect: LayoutEffect,
        from: Option<Rect>,
        pass: &PassFacts,
        limits: WindowLimits,
        resident_proxy: bool,
        change_kind: crate::LayoutChangeKind,
    ) -> PresentationDecision {
        self.native.decide_for_pass(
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
        self.native.began(begins);
    }

    fn animated_windows(&self) -> std::collections::BTreeSet<LogicalWindowId> {
        self.native.animated_windows().collect()
    }

    fn is_idle(&self) -> bool {
        self.native.is_idle()
    }

    fn advance(&mut self, _: u32) -> Vec<AnimationTick> {
        self.native.advance().into_iter().collect()
    }

    fn abandon(&mut self, window_id: LogicalWindowId) {
        self.native.abandon(window_id)
    }

    fn abandon_all(&mut self) {
        self.native.abandon_all()
    }
}

/// Seed the flights a running timeline already owns: each entry is a window
/// whose stand-in flies toward `target` — the state a hold test needs, and
/// the state the next pass sees in production. Deciding, handing the begin
/// over, and draining the pending flights leaves the window mid-flight.
pub(super) fn animated(flights: &BTreeMap<LogicalWindowId, Rect>) -> ScriptedPresentation {
    let mut native = NativeAnim::default();
    for (window_id, target) in flights {
        let PresentationDecision::Begin { from, .. } = native.decide(
            *window_id,
            Some(*target),
            *target,
            AnimationRoute::StandInFlightWithLanding,
        ) else {
            panic!("seeding a fresh flight always begins");
        };
        native.began(&[PresentationBegin {
            window_id: *window_id,
            from,
            to: *target,
        }]);
    }
    let _ = native.pending_stand_in_flights();
    ScriptedPresentation { native }
}

pub(super) fn command_pass(screen: Rect, offscreen_corner: OffscreenCorner) -> PassFacts {
    PassFacts {
        origin: PassOrigin::Command,
        space_visibility: crate::SpaceVisibility::Visible,
        screen_bounds: screen,
        offscreen_corner,
        standin_fade_out_duration_ms: 500,
    }
}
