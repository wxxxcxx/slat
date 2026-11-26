//! `spool rules list`: the window rules in effect, in matching order.
//!
//! This reads the same canonical config document the daemon reads and needs no
//! daemon: the order and the normalized `match`/`action` are static facts.

use spool_config::{discover_user, load_startup_document, report_discovery};
use spool_domain::RuleSet;
use std::fmt::Write;

const RULES_USAGE: &str = "Usage:
  spool rules list       Print the window rules in effect, in matching order
                         (reads the config file; no daemon needed)";

pub(crate) fn run(args: &[String]) -> i32 {
    match args.first().map(String::as_str) {
        None | Some("list") if args.len() <= 1 => list(),
        Some("--help") | Some("-h") | Some("help") => {
            println!("{RULES_USAGE}");
            0
        }
        _ => {
            println!("{RULES_USAGE}");
            1
        }
    }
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

/// Render the effective rule list. `index` is 1-based and is exactly the
/// number a decision and `spool dump` report.
fn render_rules(rule_set: &RuleSet) -> String {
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
    use super::render_rules;
    use spool_domain::{RuleAction, RuleMatch, RuleSet, WindowRule};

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
}
