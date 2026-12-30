use super::{
    ChainEdge, CommandKind, CommandOutcome, CommandRejection, CoreCommand, CoreEvent, CoreMachine,
    DisplayTopology, Effect, FocusSnapshot, FullscreenAction, LayoutRatioAction, Notification,
    NotificationLevel, WindowFacts,
};
use crate::{
    DisplayId, FocusDirection, LogicalWindowId, Point, ProcessId, Rect, SpaceId, SpaceInfo,
    SpaceType, WindowLayer,
};

fn standard_window(id: u64, space: u64) -> WindowFacts {
    WindowFacts {
        id: LogicalWindowId(id),
        pid: ProcessId(100),
        space: SpaceId(space),
        bundle_id: Some("com.example.app".into()),
        app_name: Some("Example".into()),
        title: Some("Main".into()),
        subrole: Some("StandardWindow".into()),
        layer: WindowLayer::Normal,
        is_standard: true,
        is_resizable: true,
        has_titlebar: true,
        is_minimized: false,
        is_full_screen: false,
        is_hidden: false,
    }
}

#[test]
fn window_facts_eligibility_uses_self_consistent_facts_without_limits() {
    let mut facts = standard_window(1, 10);
    assert!(facts.is_manageable());
    assert!(facts.is_tiling_eligible());

    facts.is_resizable = false;
    assert!(facts.is_manageable());
    assert!(!facts.is_tiling_eligible());

    facts.is_resizable = true;
    facts.is_standard = false;
    assert!(facts.is_manageable());
    assert!(!facts.is_tiling_eligible());

    facts.is_standard = true;
    facts.is_minimized = true;
    assert!(!facts.is_manageable());
    assert!(!facts.is_tiling_eligible());
}

#[test]
fn handle_event_tracks_windows_and_topology_purely() {
    let mut core = CoreMachine::new();
    let display = DisplayTopology {
        id: DisplayId("main".into()),
        frame: Rect::new(0.0, 0.0, 1440.0, 900.0),
        visible_frame: Rect::new(0.0, 25.0, 1440.0, 875.0),
        menu_bar_height: 25.0,
        spaces: vec![SpaceInfo {
            id: SpaceId(1),
            kind: SpaceType::UserDesktop,
        }],
        current_space: Some(SpaceId(1)),
        name: "Built-in".into(),
        is_active: true,
    };

    assert!(
        core.handle_event(CoreEvent::TopologyChanged {
            displays: vec![display.clone()],
            active_display: Some(display.id.clone()),
        })
        .is_empty()
    );
    assert_eq!(core.displays(), &[display]);
    assert_eq!(core.active_display(), Some(&DisplayId("main".into())));

    assert!(
        core.handle_event(CoreEvent::VisibleSpacesChanged {
            visible_spaces: vec![SpaceId(1)],
            active_space: Some(SpaceId(1)),
        })
        .is_empty()
    );
    assert_eq!(core.active_space(), Some(SpaceId(1)));
    assert_eq!(core.visible_spaces(), &[SpaceId(1)]);

    let facts = standard_window(42, 1);
    assert!(
        core.handle_event(CoreEvent::WindowAppeared {
            facts: facts.clone(),
        })
        .is_empty()
    );
    assert_eq!(core.window_facts(LogicalWindowId(42)), Some(&facts));

    let mut updated = facts;
    updated.title = Some("Updated".into());
    assert!(
        core.handle_event(CoreEvent::WindowFactsChanged {
            facts: updated.clone(),
        })
        .is_empty()
    );
    assert_eq!(core.window_facts(LogicalWindowId(42)), Some(&updated));

    assert!(
        core.handle_event(CoreEvent::WindowClosed {
            id: LogicalWindowId(42),
        })
        .is_empty()
    );
    assert_eq!(core.window_facts(LogicalWindowId(42)), None);
}

#[test]
fn focus_dependent_commands_fail_closed_when_focus_snapshot_is_empty() {
    let mut core = CoreMachine::new();
    let commands = [
        CommandKind::Swap(FocusDirection::Right),
        CommandKind::InsertFocused(ChainEdge::First),
        CommandKind::AdjustLayoutRatio(LayoutRatioAction::Grow),
        CommandKind::ToggleFloating,
        CommandKind::Maximize,
        CommandKind::Fullscreen(FullscreenAction::Toggle),
        CommandKind::Minimize,
        CommandKind::CloseWindow,
    ];

    for kind in commands {
        let (outcome, effects) =
            core.handle_command(CoreCommand::new(kind, FocusSnapshot::default()));
        assert_eq!(
            outcome,
            CommandOutcome::Rejected(CommandRejection::NoFocusedWindow)
        );
        assert!(effects.is_empty());
    }
}

#[test]
fn toggle_tiling_disables_layout_commands_until_reenabled() {
    let mut core = CoreMachine::new();
    assert!(core.is_tiling_enabled());

    let (outcome, effects) = core.handle_command(CoreCommand::new(
        CommandKind::ToggleTiling,
        FocusSnapshot::default(),
    ));
    assert_eq!(outcome, CommandOutcome::Applied { changed: true });
    assert!(effects.is_empty());
    assert!(!core.is_tiling_enabled());

    let focused = FocusSnapshot {
        window: Some(LogicalWindowId(1)),
        ..FocusSnapshot::default()
    };
    let (outcome, effects) = core.handle_command(CoreCommand::new(
        CommandKind::Swap(FocusDirection::Left),
        focused,
    ));
    assert_eq!(
        outcome,
        CommandOutcome::Rejected(CommandRejection::Disabled)
    );
    assert!(effects.is_empty());
}

#[test]
fn effect_variants_cover_all_semantic_intents() {
    let effects = vec![
        Effect::Place {
            id: LogicalWindowId(1),
            frame: Rect::new(0.0, 0.0, 720.0, 900.0),
        },
        Effect::Hide {
            id: LogicalWindowId(2),
        },
        Effect::Focus {
            id: LogicalWindowId(1),
        },
        Effect::Raise {
            id: LogicalWindowId(1),
        },
        Effect::MoveToSpace {
            id: LogicalWindowId(1),
            space: SpaceId(2),
        },
        Effect::SwitchSpace {
            display: DisplayId("main".into()),
            target: SpaceId(2),
        },
        Effect::CreateSpace {
            display: DisplayId("main".into()),
        },
        Effect::DestroySpace { space: SpaceId(2) },
        Effect::MoveSpace {
            space: SpaceId(2),
            target_index: 0,
        },
        Effect::Minimize {
            id: LogicalWindowId(1),
        },
        Effect::Close {
            id: LogicalWindowId(1),
        },
        Effect::Fullscreen {
            id: LogicalWindowId(1),
            enter: true,
        },
        Effect::QuitApp {
            pid: ProcessId(100),
        },
        Effect::WarpPointer {
            point: Point::new(360.0, 450.0),
        },
        Effect::Notify(Notification {
            level: NotificationLevel::Warning,
            title: "No neighbour".into(),
            detail: None,
        }),
    ];
    assert_eq!(effects.len(), 15);
}
