use super::super::render::{render_explain, render_rules, render_undo};
use super::support::{known, report, rule, undo, unknown};
use slat_ipc::{DumpRule, RuleDecisionReport, RuleFactsReport};
use slat_platform_api::legacy::{RuleAction, RuleMatch, RuleSet};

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
                    title_regex: Some(
                        slat_platform_api::legacy::TitlePattern::new(" - Finder$").unwrap(),
                    ),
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
        rendered
            .contains("1. settings-untouched  bundleId=\"com.apple.systempreferences\" -> ignore")
    );
    assert!(
        rendered.contains(
            "2. finder-floats  appName=\"Finder\", titleRegex=\" - Finder$\" -> floating"
        )
    );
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
                    target: slat_platform_api::legacy::RuleSpaceTarget::Index(2),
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
                    target: slat_platform_api::legacy::RuleSpaceTarget::Id(
                        slat_platform_api::legacy::SpaceId(3987),
                    ),
                    follow: false,
                    floating: false,
                },
            ),
        ],
    };
    let rendered = render_rules(&rule_set);
    assert!(
        rendered
            .contains("1. chat-to-second  appName=\"Slack\" -> space index=2 slot=1 follow=true")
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
