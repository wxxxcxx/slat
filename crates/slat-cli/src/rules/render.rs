use slat_ipc::{
    RuleDecisionReport, RuleExplainReport, RuleFactReport, RuleFactsReport, RuleUndoReport,
};
use slat_platform_api::legacy::RuleSet;
use std::fmt::Write;

pub(super) fn render_explain(report: &RuleExplainReport) -> String {
    let mut output = String::new();
    writeln!(output, "Window #{}", report.window_id).unwrap();
    writeln!(
        output,
        "  exists: {}",
        match report.exists {
            Some(true) => "yes",
            Some(false) => "no",
            None => "unknown (window facts unreadable)",
        }
    )
    .unwrap();
    writeln!(
        output,
        "  managed: {}",
        if report.managed { "yes" } else { "no" }
    )
    .unwrap();
    writeln!(
        output,
        "  rules: enabled={}{}",
        report.rules_enabled,
        if report.undone { " undone=true" } else { "" }
    )
    .unwrap();
    if let Some(source) = &report.source {
        writeln!(output, "  source: {source}").unwrap();
    }
    if let Some(facts) = &report.facts {
        writeln!(output, "  facts:").unwrap();
        for (name, fact) in fact_rows(facts) {
            writeln!(output, "    {name}={}", render_fact(fact)).unwrap();
        }
    } else {
        writeln!(output, "  facts: unavailable").unwrap();
    }
    writeln!(output, "  decision: {}", render_decision(&report.decision)).unwrap();
    for note in &report.notes {
        writeln!(output, "  note: {note}").unwrap();
    }
    output
}

fn fact_rows(facts: &RuleFactsReport) -> [(&'static str, &RuleFactReport); 7] {
    [
        ("bundleId", &facts.bundle_id),
        ("appName", &facts.app_name),
        ("title", &facts.title),
        ("subrole", &facts.subrole),
        ("firstWindowOfApp", &facts.first_window_of_app),
        ("fullscreen", &facts.fullscreen),
        ("minimized", &facts.minimized),
    ]
}

fn render_fact(fact: &RuleFactReport) -> String {
    match (&fact.known, &fact.value) {
        (false, _) => "unknown".into(),
        (true, None) => "absent".into(),
        (true, Some(value)) if value == "true" || value == "false" => value.clone(),
        (true, Some(value)) => format!("{value:?}"),
    }
}

fn render_decision(decision: &Option<RuleDecisionReport>) -> String {
    let Some(decision) = decision else {
        return "not recorded (the daemon has not evaluated this window)".into();
    };
    let Some(rule) = &decision.rule else {
        return "no rule matched".into();
    };
    let name = rule
        .name
        .as_deref()
        .map(|name| format!(" {name:?}"))
        .unwrap_or_default();
    let mut line = format!("rule #{}{name} ({})", rule.index, rule.action);
    if let Some(application) = &decision.application {
        write!(line, " -> {application}").unwrap();
    }
    if let Some(detail) = &decision.detail {
        write!(line, " ({detail})").unwrap();
    }
    line
}

/// Render `rules undo` from the daemon's report.
pub(super) fn render_undo(report: &RuleUndoReport) -> String {
    let window = report.window_id;
    let target = report
        .target_space
        .map(|space| format!("Space #{space}"))
        .unwrap_or_else(|| "its visible Space".into());
    let from = report
        .from_space
        .map(|space| format!(" (was Space #{space})"))
        .unwrap_or_default();
    let cleared = if report.cleared_decision || report.cleared_class_override {
        " Rule state cleared."
    } else {
        ""
    };
    match report.outcome.as_str() {
        "moved" => format!(
            "✅ Window #{window} moved back to {target}{from}.{cleared}{}",
            detail_suffix(report)
        ),
        "partial" => format!(
            "⚠️ Window #{window} moved back to {target}{from}, but not everything succeeded.{} Rule state cleared.",
            detail_suffix(report)
        ),
        "alreadyVisible" => format!(
            "Window #{window} is already in the visible {target}; no move was needed.{cleared}{}",
            detail_suffix(report)
        ),
        "notFound" => format!(
            "❌ Window #{window} does not exist in the current window inventory; nothing was changed."
        ),
        "unreadable" => format!(
            "❌ Could not read window #{window}'s facts; nothing was changed.{}",
            detail_suffix(report)
        ),
        "unsupported" => format!(
            "❌ The platform cannot move windows between Spaces; window #{window} stays where it is."
        ),
        _ => format!(
            "❌ Window #{window} could not be moved back to {target}; it stays where it is.{}",
            detail_suffix(report)
        ),
    }
}

fn detail_suffix(report: &RuleUndoReport) -> String {
    report
        .detail
        .as_deref()
        .map(|detail| format!(" Reason: {detail}"))
        .unwrap_or_default()
}

/// Render the effective rule list. `index` is 1-based and is exactly the
/// number a decision and `slat dump` report.
pub(crate) fn render_rules(rule_set: &RuleSet) -> String {
    let mut output = String::new();
    writeln!(
        output,
        "windowRules: enabled={} adoptExisting={} rules={}",
        rule_set.enabled,
        rule_set.adopt_existing,
        rule_set.rules.len()
    )
    .unwrap();
    if !rule_set.enabled {
        writeln!(
            output,
            "windowRules are disabled; no rule is evaluated or applied."
        )
        .unwrap();
    }
    if rule_set.rules.is_empty() {
        writeln!(
            output,
            "  (no rules; every window follows the built-in classifier)"
        )
        .unwrap();
        return output;
    }
    for (index, rule) in rule_set.rules.iter().enumerate() {
        writeln!(
            output,
            "  {}. {}  {}",
            index + 1,
            rule.name.as_deref().unwrap_or("(unnamed)"),
            rule.summary()
        )
        .unwrap();
    }
    output
}
