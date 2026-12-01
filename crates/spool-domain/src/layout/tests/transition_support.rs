use crate::layout::{
    FrameTransition, InteractivePreview, InteractivePreviewEntry, LayoutEffect, LayoutWindowReason,
    SettledDiffAction, SettledPreview, SettledPreviewEntry, TransitionHold, TransitionKind,
    transition_decision,
};
use crate::{
    AnimationTick, LayoutPresentation, OffscreenCorner, PassFacts, PassOrigin, PresentFrames,
    PresentationBegin, PresentationDecision, Rect, WindowId,
};
use std::collections::{BTreeMap, HashMap};

/// A hand-built preview entry for the decision-level tests below.
pub(super) fn write_entry(
    window_id: WindowId,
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
    window_id: WindowId,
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

/// A presentation for the landing tests: the production decision body
/// over hand-built holds — the state the scheduler would supply in
/// production.
pub(super) struct ScriptedPresentation {
    active: BTreeMap<WindowId, TransitionHold>,
}

impl LayoutPresentation for ScriptedPresentation {
    fn decide(
        &mut self,
        window_id: WindowId,
        effect: LayoutEffect,
        from: Option<Rect>,
        pass: &PassFacts,
        _: &PresentFrames,
    ) -> PresentationDecision {
        crate::layout::transition_decision(
            effect,
            from,
            self.active.get(&window_id).copied(),
            pass.origin.begins_layout_animation(),
            pass.screen_bounds,
        )
    }

    fn began(&mut self, _: &[PresentationBegin]) {}

    fn animated_windows(&self) -> std::collections::BTreeSet<WindowId> {
        self.active.keys().copied().collect()
    }

    fn is_idle(&self) -> bool {
        self.active.is_empty()
    }

    fn advance(&mut self, _: u32) -> Vec<AnimationTick> {
        Vec::new()
    }

    fn abandon(&mut self, _: WindowId) {}

    fn abandon_all(&mut self) {}
}

pub(super) fn animated(active: &BTreeMap<WindowId, TransitionHold>) -> ScriptedPresentation {
    ScriptedPresentation {
        active: active.clone(),
    }
}

pub(super) fn command_pass(screen: Rect, offscreen_corner: OffscreenCorner) -> PassFacts {
    PassFacts {
        origin: PassOrigin::Command,
        screen_bounds: screen,
        offscreen_corner,
    }
}
