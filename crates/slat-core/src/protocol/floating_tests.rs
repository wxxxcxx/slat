use super::{
    CommandKind, CommandOutcome, CommandRejection, CoreCommand, CoreEvent, CoreLayoutParams,
    CoreMachine, DisplayTopology, Effect, FocusSnapshot, WindowFacts,
};
use crate::{
    DisplayId, FocusCommand, LayoutPadding, LogicalWindowId, ProcessId, Rect, RuleAction,
    RuleApplication, RuleDecision, RuleMatch, RuleSet, RuleSpaceTarget, SpaceId, SpaceInfo,
    SpaceType, TitlePattern, WindowClass, WindowLayer, WindowRule,
};
use std::num::NonZeroUsize;

fn window_with(
    id: u64,
    pid: i32,
    space: u64,
    bundle_id: &str,
    title: &str,
    is_standard: bool,
) -> WindowFacts {
    WindowFacts {
        id: LogicalWindowId(id),
        pid: ProcessId(pid),
        space: SpaceId(space),
        bundle_id: Some(bundle_id.into()),
        app_name: Some("App".into()),
        title: Some(title.into()),
        subrole: Some(if is_standard {
            "AXStandardWindow".into()
        } else {
            "AXDialog".into()
        }),
        layer: WindowLayer::Normal,
        is_standard,
        is_resizable: true,
        has_titlebar: true,
        is_minimized: false,
        is_full_screen: false,
        is_hidden: false,
    }
}

fn focus_of(id: u64) -> FocusSnapshot {
    FocusSnapshot {
        window: Some(LogicalWindowId(id)),
        ..FocusSnapshot::default()
    }
}

fn machine_with_rules(rules: RuleSet) -> CoreMachine {
    let params = CoreLayoutParams {
        space_padding: LayoutPadding {
            top: 0.0,
            bottom: 0.0,
            left: 0.0,
            right: 0.0,
        },
        container_padding: 0.0,
        ..CoreLayoutParams::default()
    };
    let mut core = CoreMachine::with_layout_params(params).with_rules(rules);
    let display = DisplayTopology {
        id: DisplayId("main".into()),
        frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
        visible_frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
        menu_bar_height: 0.0,
        spaces: vec![
            SpaceInfo {
                id: SpaceId(1),
                kind: SpaceType::UserDesktop,
            },
            SpaceInfo {
                id: SpaceId(2),
                kind: SpaceType::UserDesktop,
            },
        ],
        current_space: Some(SpaceId(1)),
        name: "Main".into(),
        is_active: true,
    };
    core.handle_event(CoreEvent::TopologyChanged {
        displays: vec![display],
        active_display: Some(DisplayId("main".into())),
    });
    core.handle_event(CoreEvent::VisibleSpacesChanged {
        visible_spaces: vec![SpaceId(1)],
        active_space: Some(SpaceId(1)),
    });
    core
}

fn placed_ids(effects: &[Effect]) -> Vec<LogicalWindowId> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Place { id, .. } => Some(*id),
            _ => None,
        })
        .collect()
}

#[test]
fn toggle_floating_round_trip_and_layer_focus_navigation() {
    let mut core = machine_with_rules(RuleSet::empty());
    core.handle_event(CoreEvent::WindowAppeared {
        facts: window_with(1, 100, 1, "com.example.a", "A", true),
    });
    core.handle_event(CoreEvent::WindowAppeared {
        facts: window_with(2, 100, 1, "com.example.b", "B", true),
    });

    // Toggle window 2 from tiled -> floating: window 1 reflows to full screen,
    // window 2 joins FloatingLayer & user_floating, and is raised/focused.
    let (outcome, effects) =
        core.handle_command(CoreCommand::new(CommandKind::ToggleFloating, focus_of(2)));
    assert_eq!(outcome, CommandOutcome::Applied { changed: true });
    assert_eq!(
        core.window_chain(SpaceId(1)).unwrap().window_ids(),
        vec![LogicalWindowId(1)]
    );
    assert!(
        core.floating_layer(SpaceId(1))
            .unwrap()
            .contains(LogicalWindowId(2))
    );
    assert!(core.is_user_floating(SpaceId(1), LogicalWindowId(2)));
    assert_eq!(placed_ids(&effects), vec![LogicalWindowId(1)]);
    assert!(effects.contains(&Effect::Raise {
        id: LogicalWindowId(2)
    }));

    // FocusCommand::ToggleLayer from tiled window 1 jumps to floating window 2.
    let (outcome, effects) = core.handle_command(CoreCommand::new(
        CommandKind::Focus(FocusCommand::ToggleLayer),
        focus_of(1),
    ));
    assert_eq!(outcome, CommandOutcome::Applied { changed: true });
    assert!(effects.contains(&Effect::Focus {
        id: LogicalWindowId(2)
    }));

    // FocusCommand::ToggleLayer from floating window 2 jumps back to tiled window 1.
    let (outcome, effects) = core.handle_command(CoreCommand::new(
        CommandKind::Focus(FocusCommand::ToggleLayer),
        focus_of(2),
    ));
    assert_eq!(outcome, CommandOutcome::Applied { changed: true });
    assert!(effects.contains(&Effect::Focus {
        id: LogicalWindowId(1)
    }));

    // Toggle window 2 from floating -> tiled: rejoins WindowChain and emits full-target Place.
    let (outcome, effects) =
        core.handle_command(CoreCommand::new(CommandKind::ToggleFloating, focus_of(2)));
    assert_eq!(outcome, CommandOutcome::Applied { changed: true });
    assert_eq!(
        core.window_chain(SpaceId(1)).unwrap().window_ids(),
        vec![LogicalWindowId(1), LogicalWindowId(2)]
    );
    assert!(
        !core
            .floating_layer(SpaceId(1))
            .unwrap()
            .contains(LogicalWindowId(2))
    );
    assert!(!core.is_user_floating(SpaceId(1), LogicalWindowId(2)));
    assert_eq!(
        placed_ids(&effects),
        vec![LogicalWindowId(1), LogicalWindowId(2)]
    );
}

#[test]
fn window_rules_classify_floating_ignore_slot_and_space_and_respect_user_override() {
    let rules = RuleSet {
        enabled: true,
        adopt_existing: true,
        rules: vec![
            WindowRule {
                name: Some("float-settings".into()),
                matches: RuleMatch {
                    title_regex: Some(TitlePattern::new("^Settings").unwrap()),
                    ..RuleMatch::default()
                },
                action: RuleAction::Floating,
            },
            WindowRule {
                name: Some("ignore-overlay".into()),
                matches: RuleMatch {
                    bundle_id: Some("com.example.overlay".into()),
                    ..RuleMatch::default()
                },
                action: RuleAction::Ignore,
            },
            WindowRule {
                name: Some("slot-first".into()),
                matches: RuleMatch {
                    bundle_id: Some("com.example.pinned".into()),
                    first_window_of_app: Some(true),
                    ..RuleMatch::default()
                },
                action: RuleAction::Slot {
                    index: NonZeroUsize::new(1).unwrap(),
                },
            },
            WindowRule {
                name: Some("move-space-2".into()),
                matches: RuleMatch {
                    bundle_id: Some("com.example.chat".into()),
                    ..RuleMatch::default()
                },
                action: RuleAction::Space {
                    target: RuleSpaceTarget::Index(2),
                    follow: true,
                    floating: false,
                },
            },
        ],
    };

    let mut core = machine_with_rules(rules);

    // 1. Normal window tiles at slot 0.
    core.handle_event(CoreEvent::WindowAppeared {
        facts: window_with(1, 100, 1, "com.example.editor", "Code", true),
    });
    assert_eq!(
        core.window_chain(SpaceId(1)).unwrap().window_ids(),
        vec![LogicalWindowId(1)]
    );

    // 2. "Settings" matches float-settings -> placed in FloatingLayer, not WindowChain.
    let effects = core.handle_event(CoreEvent::WindowAppeared {
        facts: window_with(2, 101, 1, "com.example.editor", "Settings — General", true),
    });
    assert!(
        core.floating_layer(SpaceId(1))
            .unwrap()
            .contains(LogicalWindowId(2))
    );
    assert!(
        !core
            .window_chain(SpaceId(1))
            .unwrap()
            .contains(LogicalWindowId(2))
    );
    assert_eq!(
        core.rule_class_override(LogicalWindowId(2)),
        Some(WindowClass::Floating)
    );
    assert!(effects.contains(&Effect::Raise {
        id: LogicalWindowId(2)
    }));

    // 3. Ignored window is neither tiled nor floating, until user toggles it.
    let effects = core.handle_event(CoreEvent::WindowAppeared {
        facts: window_with(3, 102, 1, "com.example.overlay", "HUD", true),
    });
    assert!(effects.is_empty());
    assert_eq!(
        core.rule_class_override(LogicalWindowId(3)),
        Some(WindowClass::Ignored)
    );
    assert!(
        !core
            .window_chain(SpaceId(1))
            .unwrap()
            .contains(LogicalWindowId(3))
    );
    assert!(
        !core
            .floating_layer(SpaceId(1))
            .unwrap()
            .contains(LogicalWindowId(3))
    );

    // User toggles the rule-ignored window -> adopted into FloatingLayer and marked UserOverridden.
    let (outcome, _) =
        core.handle_command(CoreCommand::new(CommandKind::ToggleFloating, focus_of(3)));
    assert_eq!(outcome, CommandOutcome::Applied { changed: true });
    assert!(
        core.floating_layer(SpaceId(1))
            .unwrap()
            .contains(LogicalWindowId(3))
    );
    assert_eq!(core.rule_class_override(LogicalWindowId(3)), None);
    assert!(matches!(
        core.rule_decision(LogicalWindowId(3)),
        Some(RuleDecision::Matched {
            application: RuleApplication::UserOverridden,
            ..
        })
    ));

    // 4. First window of com.example.pinned inserts at slot 1 (index 0); second window appends.
    core.handle_event(CoreEvent::WindowAppeared {
        facts: window_with(4, 200, 1, "com.example.pinned", "First", true),
    });
    assert_eq!(
        core.window_chain(SpaceId(1)).unwrap().window_ids(),
        vec![LogicalWindowId(4), LogicalWindowId(1)]
    );
    core.handle_event(CoreEvent::WindowAppeared {
        facts: window_with(5, 200, 1, "com.example.pinned", "Second", true),
    });
    assert_eq!(
        core.window_chain(SpaceId(1)).unwrap().window_ids(),
        vec![LogicalWindowId(4), LogicalWindowId(1), LogicalWindowId(5)]
    );

    // 5. Space move rule emits MoveToSpace + SwitchSpace (follow=true).
    let effects = core.handle_event(CoreEvent::WindowAppeared {
        facts: window_with(6, 300, 1, "com.example.chat", "Chat", true),
    });
    assert!(effects.contains(&Effect::MoveToSpace {
        id: LogicalWindowId(6),
        space: SpaceId(2),
    }));
    assert!(effects.contains(&Effect::SwitchSpace {
        display: DisplayId("main".into()),
        target: SpaceId(2),
    }));
}

#[test]
fn toggle_floating_rejects_unmanaged_window_and_absent_focus() {
    let mut core = machine_with_rules(RuleSet::empty());

    let (outcome, effects) = core.handle_command(CoreCommand::new(
        CommandKind::ToggleFloating,
        FocusSnapshot::default(),
    ));
    assert_eq!(
        outcome,
        CommandOutcome::Rejected(CommandRejection::NoFocusedWindow)
    );
    assert!(effects.is_empty());

    let (outcome, effects) =
        core.handle_command(CoreCommand::new(CommandKind::ToggleFloating, focus_of(999)));
    assert_eq!(
        outcome,
        CommandOutcome::Rejected(CommandRejection::NoFocusedWindow)
    );
    assert!(effects.is_empty());
}
