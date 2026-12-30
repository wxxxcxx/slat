use super::{
    CommandKind, CommandOutcome, CommandRejection, CoreCommand, CoreEvent, CoreLayoutParams,
    CoreMachine, DisplayTopology, Effect, FocusSnapshot, WindowFacts,
};
use crate::{
    DestroySpaceTarget, DisplayId, DisplayTarget, FocusDirection, LayoutPadding, LogicalWindowId,
    MoveSpaceTarget, ProcessId, Rect, SpaceId, SpaceInfo, SpaceStep, SpaceTarget, SpaceType,
    WindowLayer,
};

fn standard_window(id: u64, space: u64) -> WindowFacts {
    WindowFacts {
        id: LogicalWindowId(id),
        pid: ProcessId(100),
        space: SpaceId(space),
        bundle_id: Some("com.example.app".into()),
        app_name: Some("Example".into()),
        title: Some(format!("Win {id}")),
        subrole: Some("AXStandardWindow".into()),
        layer: WindowLayer::Normal,
        is_standard: true,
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

fn dual_display_machine() -> CoreMachine {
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
    let mut core = CoreMachine::with_layout_params(params);
    let left = DisplayTopology {
        id: DisplayId("left".into()),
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
            SpaceInfo {
                id: SpaceId(3),
                kind: SpaceType::FullscreenApp,
            },
        ],
        current_space: Some(SpaceId(1)),
        name: "Left".into(),
        is_active: true,
    };
    let right = DisplayTopology {
        id: DisplayId("right".into()),
        frame: Rect::new(1000.0, 0.0, 1000.0, 800.0),
        visible_frame: Rect::new(1000.0, 0.0, 1000.0, 800.0),
        menu_bar_height: 0.0,
        spaces: vec![SpaceInfo {
            id: SpaceId(10),
            kind: SpaceType::UserDesktop,
        }],
        current_space: Some(SpaceId(10)),
        name: "Right".into(),
        is_active: false,
    };
    core.handle_event(CoreEvent::TopologyChanged {
        displays: vec![left, right],
        active_display: Some(DisplayId("left".into())),
    });
    core.handle_event(CoreEvent::VisibleSpacesChanged {
        visible_spaces: vec![SpaceId(1), SpaceId(10)],
        active_space: Some(SpaceId(1)),
    });
    core
}

#[test]
fn switch_space_and_move_to_space_emit_semantic_effects_and_reflow_background_space() {
    let mut core = dual_display_machine();
    core.handle_event(CoreEvent::WindowAppeared {
        facts: standard_window(1, 1),
    });
    core.handle_event(CoreEvent::WindowAppeared {
        facts: standard_window(2, 1),
    });

    // SwitchSpace(Next) from Space 1 -> Space 2.
    let (outcome, effects) = core.handle_command(CoreCommand::new(
        CommandKind::SwitchSpace(SpaceTarget::Step(SpaceStep::Next)),
        focus_of(1),
    ));
    assert_eq!(outcome, CommandOutcome::Applied { changed: true });
    assert_eq!(
        effects,
        vec![Effect::SwitchSpace {
            display: DisplayId("left".into()),
            target: SpaceId(2),
        }]
    );

    // SwitchSpace to already-current Space 1 is a no-op.
    let (outcome, effects) = core.handle_command(CoreCommand::new(
        CommandKind::SwitchSpace(SpaceTarget::Index(1)),
        focus_of(1),
    ));
    assert_eq!(outcome, CommandOutcome::Applied { changed: false });
    assert!(effects.is_empty());

    // MoveToSpace(Index(2), follow=true) emits MoveToSpace + SwitchSpace.
    let (outcome, effects) = core.handle_command(CoreCommand::new(
        CommandKind::MoveToSpace {
            target: SpaceTarget::Index(2),
            follow: true,
        },
        focus_of(1),
    ));
    assert_eq!(outcome, CommandOutcome::Applied { changed: true });
    assert_eq!(
        effects,
        vec![
            Effect::MoveToSpace {
                id: LogicalWindowId(1),
                space: SpaceId(2),
            },
            Effect::SwitchSpace {
                display: DisplayId("left".into()),
                target: SpaceId(2),
            },
        ]
    );

    // MoveToSpace to the window's own Space rejects with AlreadyInState.
    let (outcome, effects) = core.handle_command(CoreCommand::new(
        CommandKind::MoveToSpace {
            target: SpaceTarget::Id(SpaceId(1)),
            follow: false,
        },
        focus_of(1),
    ));
    assert_eq!(
        outcome,
        CommandOutcome::Rejected(CommandRejection::AlreadyInState)
    );
    assert!(effects.is_empty());

    // When platform confirms membership change (WindowFactsChanged to Space 2),
    // core reflows BOTH source Space 1 (window 2 full-screen) and background Space 2 (window 1).
    let moved_effects = core.handle_event(CoreEvent::WindowFactsChanged {
        facts: standard_window(1, 2),
    });
    assert!(moved_effects.contains(&Effect::Place {
        id: LogicalWindowId(2),
        frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
    }));
    assert!(moved_effects.contains(&Effect::Place {
        id: LogicalWindowId(1),
        frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
    }));
}

#[test]
fn move_to_display_and_space_lifecycle_enforce_guards() {
    let mut core = dual_display_machine();
    core.handle_event(CoreEvent::WindowAppeared {
        facts: standard_window(1, 1),
    });

    // MoveToDisplay Right moves window 1 to Space 10 on right display.
    let (outcome, effects) = core.handle_command(CoreCommand::new(
        CommandKind::MoveToDisplay {
            target: DisplayTarget::Direction(FocusDirection::Right),
            follow: true,
        },
        focus_of(1),
    ));
    assert_eq!(outcome, CommandOutcome::Applied { changed: true });
    assert_eq!(
        effects,
        vec![
            Effect::MoveToSpace {
                id: LogicalWindowId(1),
                space: SpaceId(10),
            },
            Effect::Focus {
                id: LogicalWindowId(1),
            },
            Effect::Raise {
                id: LogicalWindowId(1),
            },
        ]
    );

    // CreateSpace on active display emits Effect::CreateSpace.
    let (outcome, effects) = core.handle_command(CoreCommand::new(
        CommandKind::CreateSpace,
        FocusSnapshot::default(),
    ));
    assert_eq!(outcome, CommandOutcome::Applied { changed: true });
    assert_eq!(
        effects,
        vec![Effect::CreateSpace {
            display: DisplayId("left".into()),
        }]
    );

    // DestroySpace(Index(2)) on left display (2 desktops) succeeds.
    let (outcome, effects) = core.handle_command(CoreCommand::new(
        CommandKind::DestroySpace(DestroySpaceTarget::Index(2)),
        FocusSnapshot::default(),
    ));
    assert_eq!(outcome, CommandOutcome::Applied { changed: true });
    assert_eq!(effects, vec![Effect::DestroySpace { space: SpaceId(2) }]);

    // DestroySpace on right display (only 1 desktop) rejects with CannotDestroyLastSpace.
    let (outcome, effects) = core.handle_command(CoreCommand::new(
        CommandKind::DestroySpace(DestroySpaceTarget::Current),
        FocusSnapshot {
            active_display: Some(DisplayId("right".into())),
            ..FocusSnapshot::default()
        },
    ));
    assert_eq!(
        outcome,
        CommandOutcome::Rejected(CommandRejection::CannotDestroyLastSpace)
    );
    assert!(effects.is_empty());

    // MoveSpace(Next) on left display moves Space 1 to index 1.
    let (outcome, effects) = core.handle_command(CoreCommand::new(
        CommandKind::MoveSpace(MoveSpaceTarget::Next),
        FocusSnapshot::default(),
    ));
    assert_eq!(outcome, CommandOutcome::Applied { changed: true });
    assert_eq!(
        effects,
        vec![Effect::MoveSpace {
            space: SpaceId(1),
            target_index: 1,
        }]
    );

    // MoveSpace(Prev) at index 0 rejects with InvalidTarget (out of range).
    let (outcome, effects) = core.handle_command(CoreCommand::new(
        CommandKind::MoveSpace(MoveSpaceTarget::Prev),
        FocusSnapshot::default(),
    ));
    assert_eq!(
        outcome,
        CommandOutcome::Rejected(CommandRejection::InvalidTarget)
    );
    assert!(effects.is_empty());
}
