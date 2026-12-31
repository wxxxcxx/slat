use slat_ipc::{
    RuleDecisionReport, RuleExplainReport, RuleFactReport, RuleFactsReport, RuleUndoReport,
};
use slat_platform_api::legacy::{RuleAction, RuleMatch, WindowRule};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

pub(super) fn rule(name: Option<&str>, matches: RuleMatch, action: RuleAction) -> WindowRule {
    WindowRule {
        name: name.map(str::to_owned),
        matches,
        action,
    }
}

pub(super) fn known(value: &str) -> RuleFactReport {
    RuleFactReport {
        known: true,
        value: Some(value.to_owned()),
    }
}

pub(super) fn absent() -> RuleFactReport {
    RuleFactReport {
        known: true,
        value: None,
    }
}

pub(super) fn unknown() -> RuleFactReport {
    RuleFactReport {
        known: false,
        value: None,
    }
}

pub(super) fn facts() -> RuleFactsReport {
    RuleFactsReport {
        bundle_id: known("com.example.rules"),
        app_name: known("Scripted"),
        title: absent(),
        subrole: known("AXStandardWindow"),
        first_window_of_app: known("true"),
        fullscreen: known("false"),
        minimized: absent(),
    }
}

pub(super) fn report(decision: Option<RuleDecisionReport>) -> RuleExplainReport {
    RuleExplainReport {
        window_id: 2,
        exists: Some(true),
        managed: true,
        rules_enabled: true,
        undone: false,
        source: Some("new".into()),
        facts: Some(facts()),
        decision,
        notes: Vec::new(),
    }
}

pub(super) fn undo(outcome: &str) -> RuleUndoReport {
    RuleUndoReport {
        window_id: 7,
        outcome: outcome.into(),
        target_space: Some(1),
        from_space: Some(2),
        cleared_decision: true,
        cleared_class_override: false,
        detail: None,
    }
}

pub(super) fn temp_socket(name: &str) -> PathBuf {
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    PathBuf::from("/tmp").join(format!(
        "slat-cli-rules-{name}-{}-{unique}.sock",
        std::process::id()
    ))
}
