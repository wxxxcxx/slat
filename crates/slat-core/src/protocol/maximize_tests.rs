use super::test_support::TestWorld;
use super::{
    CommandKind, CommandOutcome, CommandRejection, CoreCommand, CoreLayoutParams, CoreMachine,
    DisplaySpaces, Effect, FocusSnapshot, WindowFacts, WindowOrigin,
};
use crate::{
    DisplayId, FocusCommand, FocusDirection, LayoutPadding, LogicalWindowId, ProcessId, Rect,
    SpaceId, SpaceInfo, SpaceType, WindowLayer,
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
        origin: WindowOrigin::Appeared,
        constraints: crate::SizeConstraints::default(),
    }
}

fn dialog_window(id: u64, space: u64) -> WindowFacts {
    WindowFacts {
        is_standard: false,
        subrole: Some("AXDialog".into()),
        ..standard_window(id, space)
    }
}

fn focus_of(id: u64) -> FocusSnapshot {
    FocusSnapshot {
        window: Some(LogicalWindowId(id)),
        ..FocusSnapshot::default()
    }
}

fn machine_two_spaces() -> (CoreMachine, TestWorld) {
    let params = CoreLayoutParams {
        space_padding: LayoutPadding {
            top: 10.0,
            bottom: 10.0,
            left: 10.0,
            right: 10.0,
        },
        container_padding: 5.0,
        ..CoreLayoutParams::default()
    };
    let mut core = CoreMachine::with_layout_params(params);
    let display = DisplaySpaces {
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
    let mut world = TestWorld::with_displays(vec![display]);
    world.apply(&mut core);
    (core, world)
}

#[test]
fn maximize_enter_emits_place_and_hide_leaves_dialogs_visible_and_blocks_tiling_edits() {
    let (mut core, mut world) = machine_two_spaces();
    world.add_window(&mut core, standard_window(1, 1));
    world.add_window(&mut core, standard_window(2, 1));
    world.add_window(&mut core, dialog_window(3, 1));

    // Enter Maximize on window 1.
    let (outcome, effects) =
        core.handle_command(CoreCommand::new(CommandKind::Maximize, focus_of(1)));
    assert_eq!(outcome, CommandOutcome::Applied { changed: true });
    assert_eq!(core.maximized_window(SpaceId(1)), Some(LogicalWindowId(1)));
    assert!(core.is_maximizing(SpaceId(1)));

    // Target gets full padded rect: inset 10 (space) + 5 (container) = 15 on each side.
    assert!(effects.contains(&Effect::Place {
        id: LogicalWindowId(1),
        frame: Rect::new(15.0, 15.0, 970.0, 770.0),
        slot: Rect::new(15.0, 15.0, 970.0, 770.0),
    }));
    // Standard sibling window 2 is hidden; non-standard dialog 3 is NOT hidden.
    assert!(effects.contains(&Effect::Hide {
        id: LogicalWindowId(2),
    }));
    assert!(!effects.contains(&Effect::Hide {
        id: LogicalWindowId(3),
    }));

    // Tiling edits & directional focus are blocked while Maximize is active.
    let (outcome, effects) = core.handle_command(CoreCommand::new(
        CommandKind::Swap(FocusDirection::Right),
        focus_of(1),
    ));
    assert_eq!(
        outcome,
        CommandOutcome::Rejected(CommandRejection::BlockedByMaximize)
    );
    assert!(effects.is_empty());

    let (outcome, effects) = core.handle_command(CoreCommand::new(
        CommandKind::Focus(FocusCommand::Right),
        focus_of(1),
    ));
    assert_eq!(
        outcome,
        CommandOutcome::Rejected(CommandRejection::BlockedByMaximize)
    );
    assert!(effects.is_empty());

    // Pressing Maximize again exits and restores full-target Place for both tiled windows.
    let (outcome, effects) =
        core.handle_command(CoreCommand::new(CommandKind::Maximize, focus_of(1)));
    assert_eq!(outcome, CommandOutcome::Applied { changed: true });
    assert_eq!(core.maximized_window(SpaceId(1)), None);
    let placed_ids: Vec<LogicalWindowId> = effects
        .iter()
        .filter_map(|e| match e {
            Effect::Place { id, .. } => Some(*id),
            _ => None,
        })
        .collect();
    assert_eq!(placed_ids, vec![LogicalWindowId(1), LogicalWindowId(2)]);
}

#[test]
fn maximize_rejects_unmaximizable_windows_via_window_facts_capability() {
    let (mut core, mut world) = machine_two_spaces();
    let mut fixed = standard_window(1, 1);
    fixed.is_resizable = false;
    world.add_window(&mut core, fixed);
    world.add_window(&mut core, dialog_window(2, 1));

    let (outcome, effects) =
        core.handle_command(CoreCommand::new(CommandKind::Maximize, focus_of(1)));
    assert_eq!(
        outcome,
        CommandOutcome::Rejected(CommandRejection::Unsupported)
    );
    assert!(effects.is_empty());

    let (outcome, effects) =
        core.handle_command(CoreCommand::new(CommandKind::Maximize, focus_of(2)));
    assert_eq!(
        outcome,
        CommandOutcome::Rejected(CommandRejection::Unsupported)
    );
    assert!(effects.is_empty());
}

#[test]
fn maximize_auto_exits_on_sibling_focus_target_close_new_window_and_view_hide() {
    let (mut core, mut world) = machine_two_spaces();
    world.add_window(&mut core, standard_window(1, 1));
    world.add_window(&mut core, standard_window(2, 1));
    world.add_window(&mut core, dialog_window(3, 1));

    // 1. Focusing a non-standard dialog keeps Maximize active.
    core.handle_command(CoreCommand::new(CommandKind::Maximize, focus_of(1)));
    assert!(
        world
            .set_focus(&mut core, Some(LogicalWindowId(3)))
            .is_empty()
    );
    assert_eq!(core.maximized_window(SpaceId(1)), Some(LogicalWindowId(1)));

    // 2. Focusing another managed window of the same Space auto-exits Maximize.
    let effects = world.set_focus(&mut core, Some(LogicalWindowId(2)));
    assert_eq!(core.maximized_window(SpaceId(1)), None);
    assert!(
        effects
            .iter()
            .any(|e| matches!(e, Effect::Place { id, .. } if *id == LogicalWindowId(1)))
    );
    assert!(
        effects
            .iter()
            .any(|e| matches!(e, Effect::Place { id, .. } if *id == LogicalWindowId(2)))
    );

    // 3. Switching view (hiding Space 1 in WorldFacts displays) auto-exits Maximize.
    core.handle_command(CoreCommand::new(CommandKind::Maximize, focus_of(1)));
    assert_eq!(core.maximized_window(SpaceId(1)), Some(LogicalWindowId(1)));
    let effects = world.switch_display_space(&mut core, 0, SpaceId(2));
    assert_eq!(core.maximized_window(SpaceId(1)), None);
    assert!(
        effects
            .iter()
            .any(|e| matches!(e, Effect::Place { id, .. } if *id == LogicalWindowId(1)))
    );

    // Switch back to Space 1 and test target close auto-exit.
    world.switch_display_space(&mut core, 0, SpaceId(1));
    core.handle_command(CoreCommand::new(CommandKind::Maximize, focus_of(1)));
    let effects = world.remove_window(&mut core, LogicalWindowId(1));
    assert_eq!(core.maximized_window(SpaceId(1)), None);
    assert!(
        effects
            .iter()
            .any(|e| matches!(e, Effect::Place { id, .. } if *id == LogicalWindowId(2)))
    );

    // 4. New standard tiled window appearing on a maximizing Space exits Maximize.
    core.handle_command(CoreCommand::new(CommandKind::Maximize, focus_of(2)));
    assert_eq!(core.maximized_window(SpaceId(1)), Some(LogicalWindowId(2)));
    let effects = world.add_window(&mut core, standard_window(4, 1));
    assert_eq!(core.maximized_window(SpaceId(1)), None);
    assert!(
        effects
            .iter()
            .any(|e| matches!(e, Effect::Place { id, .. } if *id == LogicalWindowId(2)))
    );
    assert!(
        effects
            .iter()
            .any(|e| matches!(e, Effect::Place { id, .. } if *id == LogicalWindowId(4)))
    );
}

#[test]
fn maximize_place_respects_binding_constraints() {
    let (mut core, mut world) = machine_two_spaces();
    let mut window = standard_window(1, 1);
    window.constraints = crate::SizeConstraints {
        min: None,
        max: Some(crate::Size::new(400.0, 300.0)),
    };
    world.add_window(&mut core, window);

    let (_, effects) = core.handle_command(CoreCommand::new(CommandKind::Maximize, focus_of(1)));
    assert!(effects.contains(&Effect::Place {
        id: LogicalWindowId(1),
        frame: Rect::new(300.0, 250.0, 400.0, 300.0),
        slot: Rect::new(15.0, 15.0, 970.0, 770.0),
    }));
}
