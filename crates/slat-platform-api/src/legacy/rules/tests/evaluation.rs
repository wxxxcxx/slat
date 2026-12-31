use super::super::{
    FactValue, MAX_TITLE_REGEX_LEN, RuleAction, RuleEvaluation, RuleMatch, RuleSet, TitlePattern,
};
use super::support::{
    degraded_live_window, degraded_live_window_without_facts, facts, matched_index, rule, rule_set,
};

#[test]
fn rules_start_enabled_without_adopting_existing_windows() {
    let rule_set = RuleSet::default();
    assert!(rule_set.enabled);
    assert!(!rule_set.adopt_existing);
    assert!(rule_set.rules.is_empty());
}

#[test]
fn every_single_key_matches_its_fact() {
    let cases = [
        (
            RuleMatch {
                bundle_id: Some("com.example.app".into()),
                ..Default::default()
            },
            true,
        ),
        (
            RuleMatch {
                bundle_id: Some("com.other.app".into()),
                ..Default::default()
            },
            false,
        ),
        (
            RuleMatch {
                app_name: Some("Example".into()),
                ..Default::default()
            },
            true,
        ),
        (
            RuleMatch {
                app_name: Some("Other".into()),
                ..Default::default()
            },
            false,
        ),
        (
            RuleMatch {
                title: Some("Example - Document".into()),
                ..Default::default()
            },
            true,
        ),
        (
            RuleMatch {
                title: Some("Example".into()),
                ..Default::default()
            },
            false,
        ),
        (
            RuleMatch {
                subrole: Some("AXStandardWindow".into()),
                ..Default::default()
            },
            true,
        ),
        (
            RuleMatch {
                subrole: Some("AXDialog".into()),
                ..Default::default()
            },
            false,
        ),
        (
            RuleMatch {
                first_window_of_app: Some(true),
                ..Default::default()
            },
            true,
        ),
        (
            RuleMatch {
                first_window_of_app: Some(false),
                ..Default::default()
            },
            false,
        ),
        (
            RuleMatch {
                fullscreen: Some(false),
                ..Default::default()
            },
            true,
        ),
        (
            RuleMatch {
                fullscreen: Some(true),
                ..Default::default()
            },
            false,
        ),
        (
            RuleMatch {
                minimized: Some(false),
                ..Default::default()
            },
            true,
        ),
        (
            RuleMatch {
                minimized: Some(true),
                ..Default::default()
            },
            false,
        ),
    ];
    for (index, (matcher, expected)) in cases.into_iter().enumerate() {
        let set = rule_set(vec![rule(matcher, RuleAction::Floating)]);
        let evaluation = set.evaluate(&facts());
        assert_eq!(
            matched_index(evaluation).is_some(),
            expected,
            "case {index}"
        );
    }
}

#[test]
fn title_regex_is_compiled_and_matches_against_the_current_title() {
    let matcher = RuleMatch {
        title_regex: Some(TitlePattern::new(" - Document$").unwrap()),
        ..Default::default()
    };
    let set = rule_set(vec![rule(matcher.clone(), RuleAction::Floating)]);
    assert_eq!(matched_index(set.evaluate(&facts())), Some(1));

    let matcher = RuleMatch {
        title_regex: Some(TitlePattern::new("^Other").unwrap()),
        ..matcher
    };
    let set = rule_set(vec![rule(matcher, RuleAction::Floating)]);
    assert_eq!(matched_index(set.evaluate(&facts())), None);
}

#[test]
fn fields_within_one_rule_are_anded() {
    let matcher = RuleMatch {
        bundle_id: Some("com.example.app".into()),
        app_name: Some("Example".into()),
        ..Default::default()
    };
    let set = rule_set(vec![rule(matcher.clone(), RuleAction::Floating)]);
    assert_eq!(matched_index(set.evaluate(&facts())), Some(1));

    let matcher = RuleMatch {
        app_name: Some("Other".into()),
        ..matcher
    };
    let set = rule_set(vec![rule(matcher, RuleAction::Floating)]);
    assert_eq!(matched_index(set.evaluate(&facts())), None);
}

#[test]
fn the_first_matching_rule_wins_and_later_rules_are_not_consulted() {
    let set = rule_set(vec![
        rule(
            RuleMatch {
                app_name: Some("Example".into()),
                ..Default::default()
            },
            RuleAction::Ignore,
        ),
        rule(
            RuleMatch {
                bundle_id: Some("com.example.app".into()),
                ..Default::default()
            },
            RuleAction::Floating,
        ),
    ]);
    assert_eq!(
        set.evaluate(&facts()),
        RuleEvaluation::Matched {
            index: 1,
            name: None,
            action: RuleAction::Ignore,
        }
    );
}

#[test]
fn no_rule_matching_is_a_clean_no_match() {
    let set = rule_set(vec![rule(
        RuleMatch {
            bundle_id: Some("com.example.missing".into()),
            ..Default::default()
        },
        RuleAction::Floating,
    )]);
    assert_eq!(set.evaluate(&facts()), RuleEvaluation::NoMatch);
    assert_eq!(RuleSet::empty().evaluate(&facts()), RuleEvaluation::NoMatch);
}

#[test]
fn an_unresolved_fact_stops_at_the_rule_that_needs_it() {
    let set = rule_set(vec![rule(
        RuleMatch {
            title: Some("Example - Document".into()),
            ..Default::default()
        },
        RuleAction::Floating,
    )]);
    let mut facts = facts();
    facts.title = FactValue::Unknown;
    assert_eq!(set.evaluate(&facts), RuleEvaluation::Unresolved);
}

#[test]
fn a_known_absent_fact_is_a_definite_no_match_not_unresolved() {
    let set = rule_set(vec![rule(
        RuleMatch {
            bundle_id: Some("com.example.app".into()),
            ..Default::default()
        },
        RuleAction::Floating,
    )]);
    let mut facts = facts();
    // `Ok(None)` from the bundle-id read: the application really has no id.
    facts.bundle_id = FactValue::Known(None);
    assert_eq!(set.evaluate(&facts), RuleEvaluation::NoMatch);

    // It can still match a rule that does not depend on the missing fact.
    let set = rule_set(vec![rule(
        RuleMatch {
            app_name: Some("Example".into()),
            ..Default::default()
        },
        RuleAction::Floating,
    )]);
    assert_eq!(matched_index(set.evaluate(&facts)), Some(1));
}

#[test]
fn a_degraded_window_leaves_ax_dependent_facts_unknown() {
    let live = degraded_live_window();
    let facts = crate::legacy::rule_facts_for_live_window(&live, FactValue::Known(None), true);
    assert!(facts.title.is_known());
    assert_eq!(facts.title, FactValue::Known(None));

    let live = degraded_live_window_without_facts();
    let facts = crate::legacy::rule_facts_for_live_window(&live, FactValue::Known(None), true);
    assert!(!facts.title.is_known());
    assert!(!facts.subrole.is_known());
    assert!(!facts.fullscreen.is_known());
    assert!(!facts.minimized.is_known());
}

#[test]
fn invalid_or_oversized_regexes_are_rejected_at_load() {
    let error = TitlePattern::new("([unclosed").unwrap_err();
    assert!(error.to_string().contains("invalid titleRegex"), "{error}");

    let long = "a".repeat(MAX_TITLE_REGEX_LEN + 1);
    let error = TitlePattern::new(&long).unwrap_err();
    assert!(error.reason.contains("limit"), "{error}");
}
