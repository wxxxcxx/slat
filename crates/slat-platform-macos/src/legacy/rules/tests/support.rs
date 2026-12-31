use super::super::{
    FactValue, RuleAction, RuleEvaluation, RuleFacts, RuleMatch, RuleSet, WindowRule,
};
use crate::legacy::{LiveWindow, ProcessId, Rect, Window, WindowId, WindowLayer};

pub(super) fn facts() -> RuleFacts {
    RuleFacts {
        bundle_id: FactValue::Known(Some("com.example.app".into())),
        app_name: FactValue::Known(Some("Example".into())),
        title: FactValue::Known(Some("Example - Document".into())),
        subrole: FactValue::Known(Some("AXStandardWindow".into())),
        first_window_of_app: FactValue::Known(true),
        fullscreen: FactValue::Known(false),
        minimized: FactValue::Known(false),
    }
}

pub(super) fn rule(matches: RuleMatch, action: RuleAction) -> WindowRule {
    WindowRule {
        name: None,
        matches,
        action,
    }
}

pub(super) fn rule_set(rules: Vec<WindowRule>) -> RuleSet {
    RuleSet {
        enabled: true,
        adopt_existing: false,
        rules,
    }
}

pub(super) fn matched_index(evaluation: RuleEvaluation) -> Option<usize> {
    match evaluation {
        RuleEvaluation::Matched { index, .. } => Some(index),
        RuleEvaluation::NoMatch | RuleEvaluation::Unresolved => None,
    }
}

pub(super) fn slot(value: usize) -> std::num::NonZeroUsize {
    std::num::NonZeroUsize::new(value).expect("test slots are 1-based")
}

pub(super) fn degraded_live_window() -> LiveWindow {
    let mut window = basic_live_window();
    window.title = None;
    window.subrole = Some("AXStandardWindow".into());
    window
}

pub(super) fn degraded_live_window_without_facts() -> LiveWindow {
    let mut window = basic_live_window();
    window.title = None;
    window.subrole = None;
    window.has_titlebar = false;
    window.is_movable = false;
    window.is_resizable = false;
    window
}

pub(super) fn basic_live_window() -> LiveWindow {
    LiveWindow {
        window: Window {
            id: WindowId(1),
            pid: ProcessId(7),
            app_name: Some("Example".into()),
            layer: WindowLayer::Normal,
            is_on_screen: true,
            snapshot: None,
            cg_bounds: Some(Rect::new(0.0, 0.0, 400.0, 300.0)),
        },
        frame: Some(Rect::new(0.0, 0.0, 400.0, 300.0)),
        title: Some("Example - Document".into()),
        subrole: Some("AXStandardWindow".into()),
        identifier: None,
        has_titlebar: true,
        is_movable: true,
        is_resizable: true,
        is_minimized: false,
        is_full_screen: false,
        is_hidden: false,
        tab_group_hash: None,
    }
}
