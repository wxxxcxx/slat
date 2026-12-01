use super::super::{ConfigFormat, load_document, load_from_source};
use super::support::{PARITY_TOML, parse, slot};
use spool_domain::RuleSet;

#[test]
fn window_rules_accept_an_empty_list_and_default_their_switches() {
    let defaults = parse("").unwrap();
    assert_eq!(defaults.container_padding, 6.0);
    assert!(RuleSet::default().enabled);

    for source in [
        "[windowRules]",
        "[windowRules]\nrules = []\n",
        "windowRules = { enabled = false, adoptExisting = true }",
    ] {
        parse(source).unwrap_or_else(|error| panic!("{source}: {error}"));
    }

    let disabled = load_document(
        "windowRules = { enabled = false, adoptExisting = true }",
        ConfigFormat::Toml,
        "config.toml",
    )
    .unwrap();
    assert_eq!(
        disabled.rule_set,
        RuleSet {
            enabled: false,
            adopt_existing: true,
            rules: Vec::new(),
        }
    );
}

#[test]
fn window_rules_parse_in_order_with_compiled_regexes_and_names() {
    let document = load_document(PARITY_TOML, ConfigFormat::Toml, "config.toml").unwrap();
    let rules = &document.rule_set.rules;
    assert_eq!(rules.len(), 2);
    assert_eq!(rules[0].name.as_deref(), Some("finder-floats"));
    assert_eq!(rules[0].matches.app_name.as_deref(), Some("Finder"));
    assert_eq!(
        rules[0]
            .matches
            .title_regex
            .as_ref()
            .map(spool_domain::TitlePattern::as_str),
        Some(" - Finder$")
    );
    assert_eq!(rules[0].action, spool_domain::RuleAction::Floating);
    assert_eq!(rules[1].name, None);
    assert_eq!(rules[1].action, spool_domain::RuleAction::Ignore);
}

#[test]
fn window_rule_space_and_slot_actions_parse_their_one_based_targets() {
    let document = load_document(
            r##"
[windowRules]
rules = [
  { name = "browser-to-desk", match = { appName = "Safari" }, action = { space = { id = "3987" } } },
  { name = "chat-to-second", match = { appName = "Slack" }, action = { space = { index = 2 }, follow = true } },
  { name = "editor-first", match = { appName = "Code" }, action = { slot = 1 } },
  { name = "terminal-desk-two", match = { appName = "Terminal" }, action = { space = { index = 2 }, slot = 1 } },
  { name = "panel-floats-there", match = { appName = "Panel" }, action = { floating = true, space = { id = "7" } } },
]
"##,
            ConfigFormat::Toml,
            "config.toml",
        )
        .unwrap();
    let rules = &document.rule_set.rules;
    assert_eq!(rules.len(), 5);
    assert_eq!(
        rules[0].action,
        spool_domain::RuleAction::Space {
            target: spool_domain::RuleSpaceTarget::Id(spool_domain::SpaceId(3987)),
            follow: false,
            floating: false,
        }
    );
    assert_eq!(
        rules[1].action,
        spool_domain::RuleAction::Space {
            target: spool_domain::RuleSpaceTarget::Index(2),
            follow: true,
            floating: false,
        }
    );
    assert_eq!(
        rules[2].action,
        spool_domain::RuleAction::Slot { index: slot(1) }
    );
    assert_eq!(
        rules[3].action,
        spool_domain::RuleAction::SpaceAtSlot {
            target: spool_domain::RuleSpaceTarget::Index(2),
            slot: slot(1),
            follow: false,
        }
    );
    assert_eq!(
        rules[4].action,
        spool_domain::RuleAction::Space {
            target: spool_domain::RuleSpaceTarget::Id(spool_domain::SpaceId(7)),
            follow: false,
            floating: true,
        }
    );

    let document = load_document(
            r#"{"windowRules":{"rules":[{"match":{"appName":"Safari"},"action":{"space":{"id":3987},"slot":2}}]}}"#,
            ConfigFormat::Json,
            "config.json",
        )
        .unwrap();
    assert_eq!(
        document.rule_set.rules[0].action,
        spool_domain::RuleAction::SpaceAtSlot {
            target: spool_domain::RuleSpaceTarget::Id(spool_domain::SpaceId(3987)),
            slot: slot(2),
            follow: false,
        }
    );
}

#[test]
fn window_rule_syntax_errors_reject_the_whole_document_with_a_path() {
    let cases = [
        (
            r#"windowRules = { rules = [ { match = { typo = "x" }, action = { floating = true } } ] }"#,
            "windowRules.rules[1].match.typo",
            "unknown field",
        ),
        (
            r#"windowRules = { rules = [ { match = {}, action = { floating = true } } ] }"#,
            "windowRules.rules[1].match",
            "at least one match key",
        ),
        (
            r#"windowRules = { rules = [ { match = { appName = "x" }, action = {} } ] }"#,
            "windowRules.rules[1].action",
            "at least one of space, slot, floating, or ignore",
        ),
        (
            r#"windowRules = { rules = [ { match = { appName = "x" }, action = { floating = false } } ] }"#,
            "windowRules.rules[1].action.floating",
            "must be true",
        ),
        (
            concat!(
                r#"windowRules = { rules = [ { match = { appName = "x" }, "#,
                r#"action = { ignore = true, floating = true } } ] }"#,
            ),
            "windowRules.rules[1].action",
            "ignore is exclusive",
        ),
        (
            concat!(
                r#"windowRules = { rules = [ { match = { appName = "x" }, "#,
                r#"action = { ignore = true, space = { index = 2 } } } ] }"#,
            ),
            "windowRules.rules[1].action",
            "ignore is exclusive",
        ),
        (
            r#"windowRules = { rules = [ { match = { appName = "x" }, action = { space = {} } } ] }"#,
            "windowRules.rules[1].action.space",
            "exactly one of id or index",
        ),
        (
            concat!(
                r#"windowRules = { rules = [ { match = { appName = "x" }, "#,
                r#"action = { space = { id = "1", index = 2 } } } ] }"#,
            ),
            "windowRules.rules[1].action.space",
            "mutually exclusive",
        ),
        (
            r#"windowRules = { rules = [ { match = { appName = "x" }, action = { space = { index = 0 } } } ] }"#,
            "windowRules.rules[1].action.space.index",
            "1-based index",
        ),
        (
            r#"windowRules = { rules = [ { match = { appName = "x" }, action = { space = { id = "desk" } } } ] }"#,
            "windowRules.rules[1].action.space.id",
            "numeric Space id",
        ),
        (
            concat!(
                r#"windowRules = { rules = [ { match = { appName = "x" }, "#,
                r#"action = { space = { id = 1, typo = 2 } } } ] }"#,
            ),
            "windowRules.rules[1].action.space.typo",
            "unknown field",
        ),
        (
            r#"windowRules = { rules = [ { match = { appName = "x" }, action = { slot = 0 } } ] }"#,
            "windowRules.rules[1].action.slot",
            "1-based index",
        ),
        (
            concat!(
                r#"windowRules = { rules = [ { match = { appName = "x" }, "#,
                r#"action = { floating = true, slot = 1 } } ] }"#,
            ),
            "windowRules.rules[1].action",
            "slot cannot be combined with floating",
        ),
        (
            r#"windowRules = { rules = [ { match = { appName = "x" }, action = { follow = true } } ] }"#,
            "windowRules.rules[1].action",
            "follow requires space",
        ),
        (
            r#"windowRules = { rules = [ { match = { appName = "x" }, action = { slot = 1, follow = false } } ] }"#,
            "windowRules.rules[1].action",
            "follow requires space",
        ),
        (
            concat!(
                r#"windowRules = { rules = [ "#,
                r#"{ name = "dup", match = { appName = "a" }, action = { ignore = true } }, "#,
                r#"{ name = "dup", match = { appName = "b" }, action = { floating = true } } ] }"#,
            ),
            "windowRules.rules[2].name",
            "must be unique",
        ),
        (
            concat!(
                r#"windowRules = { rules = [ { match = { titleRegex = "([unclosed" }, "#,
                r#"action = { floating = true } } ] }"#,
            ),
            "windowRules.rules[1].match.titleRegex",
            "invalid titleRegex",
        ),
        (
            concat!(
                r#"windowRules = { rules = [ { match = { appName = "x" }, "#,
                r#"action = { floating = true }, typo = 1 } ] }"#,
            ),
            "windowRules.rules[1].typo",
            "unknown field",
        ),
    ];
    for (source, path, message) in cases {
        let error = parse(source).unwrap_err().to_string();
        assert!(error.contains(path), "{path}: {error}");
        assert!(error.contains(message), "{path}: {error}");
    }
}

#[test]
fn invalid_rules_fall_back_to_bundled_defaults_as_a_whole() {
    let source = r#"windowRules = { rules = [ { match = { titleRegex = "(" }, action = { floating = true } } ] }"#;
    let config = load_from_source(source, Some(crate::bundled_default()));
    assert!(config.key_bindings.len() > 1);
    assert_eq!(config.container_padding, 6.0);
}
