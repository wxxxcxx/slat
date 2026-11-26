//! `spool rules`: list the rules in effect, explain one window's decision, and
//! undo a rule move.
//!
//! `list` reads the same canonical config document the daemon reads and needs
//! no daemon: the order and the normalized `match`/`action` are static facts.
//! `explain` and `undo` ask the daemon, which owns the session Decision and the
//! live Space membership.

use spool_config::{discover_user, load_startup_document, report_discovery};
use spool_domain::RuleSet;
use spool_ipc::{
    RPCMethod, RpcClient, RuleDecisionReport, RuleExplainReport, RuleFactReport, RuleFactsReport,
    RuleUndoReport,
};
use std::collections::HashMap;
use std::fmt::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

const RULES_USAGE: &str = "Usage:
  spool rules list                  Print the window rules in effect, in matching order
                                    (reads the config file; no daemon needed)
  spool rules explain <window-id>   Show one window's live facts, matched rule,
                                    application state and last error
  spool rules undo <window-id>      Move a window a rule sent to another Space back to
                                    its visible Space and clear its rule state

`spool rescue` only recalls off-screen parked windows; it does not return a
window a rule moved to another Space. Use `rules undo` for that.";

const DAEMON_UNAVAILABLE: &str =
    "❌ Could not connect to Spool daemon via Local IPC socket. Is 'spool run' running?";

pub(crate) fn run(args: &[String]) -> i32 {
    run_with_socket(args, crate::socket_path())
}

fn run_with_socket(args: &[String], socket: PathBuf) -> i32 {
    match args {
        [] => list(),
        [command] if command == "list" => list(),
        [command] if is_help(command) => {
            println!("{RULES_USAGE}");
            0
        }
        [command, window] if command == "explain" => explain(window, &socket),
        [command, window] if command == "undo" => undo(window, &socket),
        _ => {
            println!("{RULES_USAGE}");
            1
        }
    }
}

fn is_help(argument: &str) -> bool {
    matches!(argument, "--help" | "-h" | "help")
}

fn list() -> i32 {
    let discovery = discover_user();
    let path = discovery.selected_path().to_path_buf();
    report_discovery(&discovery);
    // Same startup document the daemon reads, including the all-or-nothing
    // fallback to the bundled defaults on a config error.
    let document = load_startup_document(&path);
    println!(
        "config: {} ({})",
        path.display(),
        discovery.selected_format().as_str()
    );
    print!("{}", render_rules(&document.rule_set));
    0
}

fn parse_window_id(raw: &str) -> Option<u32> {
    raw.strip_prefix('#').unwrap_or(raw).parse::<u32>().ok()
}

fn explain(raw_window: &str, socket: &Path) -> i32 {
    let Some(window_id) = parse_window_id(raw_window) else {
        println!(
            "❌ Invalid window id '{raw_window}'; expected a numeric window id (for example 1234)."
        );
        return 1;
    };
    let mut request = crate::request(RPCMethod::RulesExplain);
    request.params = Some(HashMap::from([(
        "windowId".to_owned(),
        window_id.to_string(),
    )]));
    let response = match RpcClient::new(socket).call(request, Duration::from_secs(3)) {
        Ok(response) => response,
        Err(_) => {
            println!("{DAEMON_UNAVAILABLE}");
            return 1;
        }
    };
    if !response.success {
        println!(
            "❌ Failed: {}",
            response.error.unwrap_or_else(|| "Unknown error".into())
        );
        return 1;
    }
    let report: RuleExplainReport = match serde_json::from_value(response.data.unwrap_or_default())
    {
        Ok(report) => report,
        Err(error) => {
            println!("❌ Failed: the daemon returned an unreadable rule explanation ({error})");
            return 1;
        }
    };
    println!("{}", render_explain(&report));
    // Only a readable, existing window is a successful explanation. Not-found
    // and unreadable facts are "did not do it", not success.
    if report.exists == Some(true) { 0 } else { 1 }
}

fn undo(raw_window: &str, socket: &Path) -> i32 {
    let Some(window_id) = parse_window_id(raw_window) else {
        println!(
            "❌ Invalid window id '{raw_window}'; expected a numeric window id (for example 1234)."
        );
        return 1;
    };
    let mut request = crate::request(RPCMethod::RulesUndo);
    request.params = Some(HashMap::from([(
        "windowId".to_owned(),
        window_id.to_string(),
    )]));
    let response = match RpcClient::new(socket).call(request, Duration::from_secs(30)) {
        Ok(response) => response,
        Err(_) => {
            println!("{DAEMON_UNAVAILABLE}");
            return 1;
        }
    };
    if !response.success {
        println!(
            "❌ Failed: {}",
            response.error.unwrap_or_else(|| "Unknown error".into())
        );
        return 1;
    }
    let report: RuleUndoReport = match serde_json::from_value(response.data.unwrap_or_default()) {
        Ok(report) => report,
        Err(error) => {
            println!("❌ Failed: the daemon returned an unreadable rule undo report ({error})");
            return 1;
        }
    };
    println!("{}", render_undo(&report));
    if matches!(report.outcome.as_str(), "moved" | "alreadyVisible") {
        0
    } else {
        1
    }
}

/// Render `rules explain` from the daemon's report.
fn render_explain(report: &RuleExplainReport) -> String {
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
fn render_undo(report: &RuleUndoReport) -> String {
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
/// number a decision and `spool dump` report.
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

#[cfg(test)]
mod tests {
    use super::{render_explain, render_rules, render_undo, run_with_socket};
    use spool_domain::{RuleAction, RuleMatch, RuleSet, WindowRule};
    use spool_ipc::{
        AfterResponse, DumpRule, RPCResponse, RpcServer, RuleDecisionReport, RuleExplainReport,
        RuleFactReport, RuleFactsReport, RuleUndoReport,
    };
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn rule(name: Option<&str>, matches: RuleMatch, action: RuleAction) -> WindowRule {
        WindowRule {
            name: name.map(str::to_owned),
            matches,
            action,
        }
    }

    #[test]
    fn list_prints_declaration_order_and_normalized_fields() {
        let rule_set = RuleSet {
            enabled: true,
            adopt_existing: false,
            rules: vec![
                rule(
                    Some("settings-untouched"),
                    RuleMatch {
                        bundle_id: Some("com.apple.systempreferences".into()),
                        ..Default::default()
                    },
                    RuleAction::Ignore,
                ),
                rule(
                    Some("finder-floats"),
                    RuleMatch {
                        app_name: Some("Finder".into()),
                        title_regex: Some(spool_domain::TitlePattern::new(" - Finder$").unwrap()),
                        ..Default::default()
                    },
                    RuleAction::Floating,
                ),
                rule(
                    None,
                    RuleMatch {
                        first_window_of_app: Some(true),
                        ..Default::default()
                    },
                    RuleAction::Floating,
                ),
            ],
        };
        let rendered = render_rules(&rule_set);
        assert!(rendered.contains("enabled=true adoptExisting=false rules=3"));
        assert!(
            rendered.contains(
                "1. settings-untouched  bundleId=\"com.apple.systempreferences\" -> ignore"
            )
        );
        assert!(rendered.contains(
            "2. finder-floats  appName=\"Finder\", titleRegex=\" - Finder$\" -> floating"
        ));
        assert!(rendered.contains("3. (unnamed)  firstWindowOfApp=true -> floating"));
        let first = rendered.find("1. settings-untouched").unwrap();
        let second = rendered.find("2. finder-floats").unwrap();
        assert!(first < second);
    }

    #[test]
    fn list_renders_space_and_slot_targets_with_their_ordinals() {
        let rule_set = RuleSet {
            enabled: true,
            adopt_existing: false,
            rules: vec![
                rule(
                    Some("chat-to-second"),
                    RuleMatch {
                        app_name: Some("Slack".into()),
                        ..Default::default()
                    },
                    RuleAction::SpaceAtSlot {
                        target: spool_domain::RuleSpaceTarget::Index(2),
                        slot: std::num::NonZeroUsize::new(1).unwrap(),
                        follow: true,
                    },
                ),
                rule(
                    Some("editor-first"),
                    RuleMatch {
                        app_name: Some("Code".into()),
                        ..Default::default()
                    },
                    RuleAction::Slot {
                        index: std::num::NonZeroUsize::new(1).unwrap(),
                    },
                ),
                rule(
                    Some("browser-desk"),
                    RuleMatch {
                        app_name: Some("Safari".into()),
                        ..Default::default()
                    },
                    RuleAction::Space {
                        target: spool_domain::RuleSpaceTarget::Id(spool_domain::SpaceId(3987)),
                        follow: false,
                        floating: false,
                    },
                ),
            ],
        };
        let rendered = render_rules(&rule_set);
        assert!(
            rendered.contains(
                "1. chat-to-second  appName=\"Slack\" -> space index=2 slot=1 follow=true"
            )
        );
        assert!(rendered.contains("2. editor-first  appName=\"Code\" -> slot=1"));
        assert!(rendered.contains("3. browser-desk  appName=\"Safari\" -> space id=3987"));
    }

    #[test]
    fn list_with_no_rules_says_the_classifier_is_in_charge() {
        let rendered = render_rules(&RuleSet::default());
        assert!(rendered.contains("rules=0"));
        assert!(rendered.contains("no rules"));
    }

    #[test]
    fn disabled_rules_are_visible_in_the_list() {
        let rule_set = RuleSet {
            enabled: false,
            ..RuleSet::default()
        };
        let rendered = render_rules(&rule_set);
        assert!(rendered.contains("enabled=false"));
        assert!(rendered.contains("disabled"));
    }

    fn known(value: &str) -> RuleFactReport {
        RuleFactReport {
            known: true,
            value: Some(value.to_owned()),
        }
    }

    fn absent() -> RuleFactReport {
        RuleFactReport {
            known: true,
            value: None,
        }
    }

    fn unknown() -> RuleFactReport {
        RuleFactReport {
            known: false,
            value: None,
        }
    }

    fn facts() -> RuleFactsReport {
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

    fn report(decision: Option<RuleDecisionReport>) -> RuleExplainReport {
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

    #[test]
    fn explain_renders_the_matched_rule_and_application_state() {
        let rendered = render_explain(&report(Some(RuleDecisionReport {
            rule: Some(DumpRule {
                index: 1,
                name: Some("send-to-two".into()),
                action: "space".into(),
            }),
            application: Some("deferred".into()),
            detail: Some("window is not writable yet".into()),
        })));
        assert!(rendered.contains("Window #2"), "{rendered}");
        assert!(rendered.contains("exists: yes"), "{rendered}");
        assert!(rendered.contains("managed: yes"), "{rendered}");
        assert!(rendered.contains("rules: enabled=true"), "{rendered}");
        assert!(rendered.contains("source: new"), "{rendered}");
        assert!(
            rendered.contains("bundleId=\"com.example.rules\""),
            "{rendered}"
        );
        assert!(rendered.contains("title=absent"), "{rendered}");
        assert!(rendered.contains("minimized=absent"), "{rendered}");
        assert!(rendered.contains("firstWindowOfApp=true"), "{rendered}");
        assert!(
            rendered.contains("rule #1 \"send-to-two\" (space) -> deferred"),
            "{rendered}"
        );
        assert!(
            rendered.contains("window is not writable yet"),
            "{rendered}"
        );
    }

    #[test]
    fn explain_says_no_rule_matched_and_no_decision_separately() {
        let no_match = render_explain(&report(Some(RuleDecisionReport {
            rule: None,
            application: None,
            detail: None,
        })));
        assert!(no_match.contains("decision: no rule matched"), "{no_match}");

        let no_decision = render_explain(&report(None));
        assert!(
            no_decision.contains("decision: not recorded"),
            "{no_decision}"
        );
    }

    #[test]
    fn explain_reports_a_missing_window_and_unreadable_facts_explicitly() {
        let mut missing = report(None);
        missing.exists = Some(false);
        missing.managed = false;
        missing.facts = None;
        let rendered = render_explain(&missing);
        assert!(rendered.contains("exists: no"), "{rendered}");
        assert!(rendered.contains("facts: unavailable"), "{rendered}");

        let mut unreadable = report(None);
        unreadable.exists = None;
        unreadable.facts = None;
        unreadable.notes = vec!["window facts are unreadable: timeout".into()];
        let rendered = render_explain(&unreadable);
        assert!(
            rendered.contains("exists: unknown (window facts unreadable)"),
            "{rendered}"
        );
        assert!(
            rendered.contains("note: window facts are unreadable"),
            "{rendered}"
        );
    }

    #[test]
    fn explain_marks_unknown_facts_without_pretending_they_are_absent() {
        let mut unreadable_facts = report(None);
        unreadable_facts.facts = Some(RuleFactsReport {
            bundle_id: unknown(),
            app_name: known("Scripted"),
            title: unknown(),
            subrole: unknown(),
            first_window_of_app: unknown(),
            fullscreen: unknown(),
            minimized: unknown(),
        });
        let rendered = render_explain(&unreadable_facts);
        assert!(rendered.contains("bundleId=unknown"), "{rendered}");
        assert!(rendered.contains("appName=\"Scripted\""), "{rendered}");
    }

    fn undo(outcome: &str) -> RuleUndoReport {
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

    #[test]
    fn undo_names_the_target_and_cleared_state() {
        let moved = render_undo(&undo("moved"));
        assert!(
            moved.contains("Window #7 moved back to Space #1"),
            "{moved}"
        );
        assert!(moved.contains("was Space #2"), "{moved}");
        assert!(moved.contains("Rule state cleared."), "{moved}");

        let already = render_undo(&undo("alreadyVisible"));
        assert!(
            already.contains("already in the visible Space #1"),
            "{already}"
        );
    }

    #[test]
    fn undo_partial_success_is_not_rendered_as_a_clean_move() {
        let mut partial = undo("partial");
        partial.detail = Some(
            "the window moved back, but the engine membership will be corrected by the next reconcile"
                .into(),
        );
        let rendered = render_undo(&partial);
        assert!(rendered.contains("⚠️"), "{rendered}");
        assert!(
            rendered.contains("but not everything succeeded"),
            "{rendered}"
        );
        assert!(
            rendered.contains("the window moved back, but the engine membership"),
            "the daemon's detail must reach the user: {rendered}"
        );
    }

    #[test]
    fn undo_failures_are_explicit_and_never_claim_success() {
        let not_found = render_undo(&undo("notFound"));
        assert!(not_found.contains("does not exist"), "{not_found}");
        let unsupported = render_undo(&undo("unsupported"));
        assert!(
            unsupported.contains("cannot move windows between Spaces"),
            "{unsupported}"
        );
        let mut failed = undo("failed");
        failed.detail = Some("the platform refused the Space move".into());
        let failed = render_undo(&failed);
        assert!(failed.contains("could not be moved back"), "{failed}");
        assert!(failed.contains("the platform refused"), "{failed}");
    }

    fn temp_socket(name: &str) -> PathBuf {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        PathBuf::from("/tmp").join(format!(
            "spool-cli-rules-{name}-{}-{unique}.sock",
            std::process::id()
        ))
    }

    #[test]
    fn rules_commands_reject_bad_arguments_without_a_daemon() {
        let socket = temp_socket("args");
        for args in [
            vec!["explain"],
            vec!["undo"],
            vec!["explain", "not-a-number"],
            vec!["undo", "0x10"],
            vec!["explain", "7", "extra"],
            vec!["unknown", "7"],
        ] {
            let args = args.into_iter().map(str::to_owned).collect::<Vec<_>>();
            assert_eq!(run_with_socket(&args, socket.clone()), 1, "{args:?}");
        }
        assert_eq!(run_with_socket(&["--help".to_owned()], socket), 0);
    }

    #[test]
    fn explain_and_undo_report_daemon_unavailable() {
        // No listener exists on this path; the command must say so and not
        // panic or claim the work happened.
        let socket = temp_socket("missing");
        let _ = std::fs::remove_file(&socket);
        assert_eq!(
            run_with_socket(&["explain".to_owned(), "7".to_owned()], socket.clone()),
            1
        );
        assert_eq!(
            run_with_socket(&["undo".to_owned(), "7".to_owned()], socket),
            1
        );
    }

    #[test]
    fn explain_reads_the_reports_the_daemon_sends() {
        let socket = temp_socket("explain");
        let server = RpcServer::bind(&socket).unwrap();
        let expected = report(Some(RuleDecisionReport {
            rule: Some(DumpRule {
                index: 3,
                name: Some("editor-first".into()),
                action: "slot".into(),
            }),
            application: Some("applied".into()),
            detail: None,
        }));
        let handler = expected.clone();
        let handle = std::thread::spawn(move || {
            server
                .serve_next(|request| {
                    assert_eq!(request.method, "rulesExplain");
                    assert_eq!(
                        request
                            .params
                            .as_ref()
                            .and_then(|params| params.get("windowId")),
                        Some(&"2".to_owned())
                    );
                    (
                        RPCResponse::success(request.id, serde_json::to_value(&handler).unwrap()),
                        AfterResponse::Continue,
                    )
                })
                .unwrap();
        });
        let code = run_with_socket(&["explain".to_owned(), "2".to_owned()], socket.clone());
        handle.join().unwrap();
        let _ = std::fs::remove_file(&socket);
        assert_eq!(code, 0);
    }

    #[test]
    fn undo_returns_nonzero_when_the_daemon_could_not_move_the_window() {
        let socket = temp_socket("undo");
        let server = RpcServer::bind(&socket).unwrap();
        let report = undo("notFound");
        let handle = std::thread::spawn(move || {
            server
                .serve_next(|request| {
                    assert_eq!(request.method, "rulesUndo");
                    (
                        RPCResponse::success(request.id, serde_json::to_value(&report).unwrap()),
                        AfterResponse::Continue,
                    )
                })
                .unwrap();
        });
        let code = run_with_socket(&["undo".to_owned(), "7".to_owned()], socket.clone());
        handle.join().unwrap();
        let _ = std::fs::remove_file(&socket);
        assert_eq!(code, 1);
    }

    #[test]
    fn explain_returns_nonzero_when_the_window_facts_are_unreadable() {
        let socket = temp_socket("explain-unreadable");
        let server = RpcServer::bind(&socket).unwrap();
        let mut unreadable = report(None);
        unreadable.exists = None;
        unreadable.facts = None;
        unreadable.notes = vec!["window facts are unreadable: timeout".into()];
        let handle = std::thread::spawn(move || {
            server
                .serve_next(|request| {
                    (
                        RPCResponse::success(
                            request.id,
                            serde_json::to_value(&unreadable).unwrap(),
                        ),
                        AfterResponse::Continue,
                    )
                })
                .unwrap();
        });
        let code = run_with_socket(&["explain".to_owned(), "7".to_owned()], socket.clone());
        handle.join().unwrap();
        let _ = std::fs::remove_file(&socket);
        assert_eq!(code, 1);
    }

    #[test]
    fn undo_partial_returns_nonzero_and_prints_the_detail() {
        let socket = temp_socket("undo-partial");
        let server = RpcServer::bind(&socket).unwrap();
        let mut report = undo("partial");
        report.detail = Some(
            "the window moved back, but the engine membership will be corrected by the next reconcile"
                .into(),
        );
        let handle = std::thread::spawn(move || {
            server
                .serve_next(|request| {
                    (
                        RPCResponse::success(request.id, serde_json::to_value(&report).unwrap()),
                        AfterResponse::Continue,
                    )
                })
                .unwrap();
        });
        let code = run_with_socket(&["undo".to_owned(), "7".to_owned()], socket.clone());
        handle.join().unwrap();
        let _ = std::fs::remove_file(&socket);
        assert_eq!(code, 1);
    }
}
