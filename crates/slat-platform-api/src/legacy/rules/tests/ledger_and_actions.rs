use super::super::{
    RuleAction, RuleApplication, RuleDecision, RuleDecisionLedger, RuleFacts, RuleRef,
    RuleSpaceTarget,
};
use super::support::slot;
use crate::legacy::{LogicalWindowId, SpaceId};
use slat_core::WindowClass;

#[test]
fn ledger_keeps_one_decision_per_window_and_drops_vanished_windows() {
    let mut ledger = RuleDecisionLedger::new();
    ledger.insert(LogicalWindowId(1), RuleDecision::NoMatch);
    ledger.insert(
        LogicalWindowId(2),
        RuleDecision::Matched {
            rule: RuleRef {
                index: 2,
                name: Some("float".into()),
                action: RuleAction::Floating,
            },
            application: RuleApplication::Pending,
            detail: None,
        },
    );
    assert_eq!(ledger.len(), 2);
    assert_eq!(
        ledger
            .get(LogicalWindowId(2))
            .and_then(RuleDecision::application),
        Some(RuleApplication::Pending)
    );

    ledger.mark_applied(LogicalWindowId(2));
    assert_eq!(
        ledger
            .get(LogicalWindowId(2))
            .and_then(RuleDecision::application),
        Some(RuleApplication::Applied)
    );
    assert!(ledger.get(LogicalWindowId(2)).unwrap().is_terminal());

    ledger.retain_open(&std::collections::BTreeSet::from([LogicalWindowId(1)]));
    assert_eq!(ledger.len(), 1);
    assert!(ledger.get(LogicalWindowId(2)).is_none());
}

#[test]
fn terminal_non_rule_variants_are_distinct_from_an_evaluated_no_match() {
    for decision in [RuleDecision::NotAdopted, RuleDecision::Undone] {
        assert!(decision.is_terminal());
        assert!(decision.matched_rule().is_none());
        assert!(decision.application().is_none());
        assert!(decision.detail().is_none());
        assert_ne!(decision, RuleDecision::NoMatch);
    }
    let mut ledger = RuleDecisionLedger::new();
    ledger.insert(LogicalWindowId(3), RuleDecision::NotAdopted);
    ledger.insert(LogicalWindowId(4), RuleDecision::Undone);
    // The mark helpers only touch a matched action; terminal markers keep
    // their state.
    ledger.mark_applied(LogicalWindowId(3));
    ledger.mark_failed(LogicalWindowId(4), "ignored");
    assert_eq!(
        ledger.get(LogicalWindowId(3)),
        Some(&RuleDecision::NotAdopted)
    );
    assert_eq!(ledger.get(LogicalWindowId(4)), Some(&RuleDecision::Undone));
}

#[test]
fn actions_map_to_the_engine_class_override() {
    assert_eq!(
        RuleFacts::action_override(RuleAction::Floating),
        Some(WindowClass::Floating)
    );
    assert_eq!(
        RuleFacts::action_override(RuleAction::Ignore),
        Some(WindowClass::Ignored)
    );
    assert_eq!(
        RuleFacts::action_override(RuleAction::Slot { index: slot(1) }),
        None,
        "a slot action leaves the classifier in charge"
    );
    assert_eq!(
        RuleFacts::action_override(RuleAction::Space {
            target: RuleSpaceTarget::Id(SpaceId(3)),
            follow: false,
            floating: false,
        }),
        None
    );
    assert_eq!(
        RuleFacts::action_override(RuleAction::Space {
            target: RuleSpaceTarget::Index(2),
            follow: false,
            floating: true,
        }),
        Some(WindowClass::Floating)
    );
    assert_eq!(
        RuleFacts::action_override(RuleAction::SpaceAtSlot {
            target: RuleSpaceTarget::Index(2),
            slot: slot(1),
            follow: false,
        }),
        None
    );
}

#[test]
fn move_actions_render_the_target_slot_and_follow_flag() {
    assert_eq!(
        RuleAction::Space {
            target: RuleSpaceTarget::Id(SpaceId(3987)),
            follow: false,
            floating: false,
        }
        .summary(),
        "space id=3987"
    );
    assert_eq!(
        RuleAction::SpaceAtSlot {
            target: RuleSpaceTarget::Index(2),
            slot: slot(1),
            follow: true,
        }
        .summary(),
        "space index=2 slot=1 follow=true"
    );
    assert_eq!(RuleAction::Slot { index: slot(3) }.summary(), "slot=3");
    assert_eq!(
        RuleAction::SpaceAtSlot {
            target: RuleSpaceTarget::Index(2),
            slot: slot(1),
            follow: false,
        }
        .as_str(),
        "space+slot"
    );
    assert_eq!(RuleAction::Slot { index: slot(3) }.as_str(), "slot");
    assert_eq!(
        RuleAction::SpaceAtSlot {
            target: RuleSpaceTarget::Index(2),
            slot: slot(1),
            follow: false,
        }
        .slot(),
        Some(slot(1))
    );
    assert_eq!(
        RuleAction::Space {
            target: RuleSpaceTarget::Index(2),
            follow: false,
            floating: false,
        }
        .slot(),
        None
    );
    assert_eq!(
        RuleAction::Slot { index: slot(2) }.space_target(),
        None,
        "a slot without a space target stays in the current Space"
    );
}

#[test]
fn the_ledger_records_pending_and_failed_details_without_losing_the_rule() {
    let mut ledger = RuleDecisionLedger::new();
    ledger.insert(
        LogicalWindowId(1),
        RuleDecision::Matched {
            rule: RuleRef {
                index: 1,
                name: None,
                action: RuleAction::Slot { index: slot(1) },
            },
            application: RuleApplication::Pending,
            detail: None,
        },
    );
    ledger.mark_failed(LogicalWindowId(1), "Space index out of range");
    let decision = ledger.get(LogicalWindowId(1)).unwrap();
    assert_eq!(decision.application(), Some(RuleApplication::Failed));
    assert_eq!(decision.detail(), Some("Space index out of range"));
    assert!(decision.is_terminal());
    assert_eq!(
        decision.matched_rule().map(|rule| rule.index),
        Some(1),
        "a failure keeps the rule that was applied"
    );
}
