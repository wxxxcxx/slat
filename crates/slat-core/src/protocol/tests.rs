use super::test_support::TestWorld;
use super::{
    ChainEdge, CommandKind, CommandOutcome, CommandRejection, CoreCommand, CoreLayoutParams,
    CoreMachine, DisplaySpaces, Effect, FocusSnapshot, FullscreenAction, LayoutRatioAction,
    Notification, NotificationLevel, WindowFacts, WindowOrigin, WorldFacts,
};
use crate::{
    DEFAULT_SLOT_RATIO, DisplayId, FocusDirection, LayoutPadding, LogicalWindowId, Point,
    ProcessId, Rect, SpaceId, SpaceInfo, SpaceType, WindowLayer,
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

fn single_display_machine(width: f64, height: f64, zero_padding: bool) -> (CoreMachine, TestWorld) {
    let params = if zero_padding {
        CoreLayoutParams {
            space_padding: LayoutPadding {
                top: 0.0,
                bottom: 0.0,
                left: 0.0,
                right: 0.0,
            },
            container_padding: 0.0,
            ..CoreLayoutParams::default()
        }
    } else {
        CoreLayoutParams::default()
    };
    let mut core = CoreMachine::with_layout_params(params);
    let display = DisplaySpaces {
        id: DisplayId("main".into()),
        frame: Rect::new(0.0, 0.0, width, height),
        visible_frame: Rect::new(0.0, 0.0, width, height),
        menu_bar_height: 0.0,
        spaces: vec![SpaceInfo {
            id: SpaceId(1),
            kind: SpaceType::UserDesktop,
        }],
        current_space: Some(SpaceId(1)),
        name: "Main".into(),
        is_active: true,
    };
    let mut world = TestWorld::with_displays(vec![display]);
    world.apply(&mut core);
    (core, world)
}

fn focus_of(id: u64) -> FocusSnapshot {
    FocusSnapshot {
        window: Some(LogicalWindowId(id)),
        ..FocusSnapshot::default()
    }
}

fn placed_frames(effects: &[Effect]) -> Vec<(LogicalWindowId, Rect)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Place { id, frame, .. } => Some((*id, *frame)),
            _ => None,
        })
        .collect()
}

fn assert_rect_approx(actual: Rect, expected: Rect) {
    let eps = 1e-6;
    assert!(
        (actual.origin.x - expected.origin.x).abs() < eps
            && (actual.origin.y - expected.origin.y).abs() < eps
            && (actual.size.width - expected.size.width).abs() < eps
            && (actual.size.height - expected.size.height).abs() < eps,
        "rect mismatch: actual={actual:?}, expected={expected:?}"
    );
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
    let display = DisplaySpaces {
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

    let mut world = TestWorld::with_displays(vec![display.clone()]);
    assert!(world.apply(&mut core).is_empty());
    assert_eq!(core.displays(), &[display]);
    assert_eq!(core.active_display(), Some(&DisplayId("main".into())));
    assert_eq!(core.active_space(), Some(SpaceId(1)));
    assert_eq!(core.visible_spaces(), &[SpaceId(1)]);

    let facts = standard_window(42, 1);
    assert!(!world.add_window(&mut core, facts.clone()).is_empty());
    assert_eq!(core.window_facts(LogicalWindowId(42)), Some(&facts));

    let mut updated = facts;
    updated.title = Some("Updated".into());
    updated.origin = WindowOrigin::Existing;
    assert!(!world.update_window(&mut core, updated.clone()).is_empty());
    assert_eq!(core.window_facts(LogicalWindowId(42)), Some(&updated));

    assert!(
        world
            .remove_window(&mut core, LogicalWindowId(42))
            .is_empty()
    );
    assert_eq!(core.window_facts(LogicalWindowId(42)), None);
}

#[test]
fn open_and_close_windows_emit_full_target_spine_tree_placements() {
    let (mut core, mut world) = single_display_machine(1000.0, 800.0, true);

    // 1 window fills the entire visible frame.
    let e1 = world.add_window(&mut core, standard_window(1, 1));
    let p1 = placed_frames(&e1);
    assert_eq!(p1.len(), 1);
    assert_eq!(p1[0].0, LogicalWindowId(1));
    assert_rect_approx(p1[0].1, Rect::new(0.0, 0.0, 1000.0, 800.0));

    // Re-applying identical WorldFacts is idempotent (no redundant effects).
    assert!(world.apply(&mut core).is_empty());

    // 2 windows split horizontally by DEFAULT_SLOT_RATIO.
    let e2 = world.add_window(&mut core, standard_window(2, 1));
    let p2 = placed_frames(&e2);
    assert_eq!(p2.len(), 2);
    let w0 = 1000.0 * DEFAULT_SLOT_RATIO;
    assert_eq!(p2[0].0, LogicalWindowId(1));
    assert_rect_approx(p2[0].1, Rect::new(0.0, 0.0, w0, 800.0));
    assert_eq!(p2[1].0, LogicalWindowId(2));
    assert_rect_approx(p2[1].1, Rect::new(w0, 0.0, 1000.0 - w0, 800.0));

    // 3 windows split the right column vertically by DEFAULT_SLOT_RATIO.
    let e3 = world.add_window(&mut core, standard_window(3, 1));
    let p3 = placed_frames(&e3);
    assert_eq!(p3.len(), 3);
    let h1 = 800.0 * DEFAULT_SLOT_RATIO;
    assert_eq!(p3[0].0, LogicalWindowId(1));
    assert_rect_approx(p3[0].1, Rect::new(0.0, 0.0, w0, 800.0));
    assert_eq!(p3[1].0, LogicalWindowId(2));
    assert_rect_approx(p3[1].1, Rect::new(w0, 0.0, 1000.0 - w0, h1));
    assert_eq!(p3[2].0, LogicalWindowId(3));
    assert_rect_approx(p3[2].1, Rect::new(w0, h1, 1000.0 - w0, 800.0 - h1));

    // Closing window 2 reflows windows 1 and 3 into a 2-column horizontal split.
    let e_close = world.remove_window(&mut core, LogicalWindowId(2));
    let p_close = placed_frames(&e_close);
    assert_eq!(p_close.len(), 2);
    assert_eq!(p_close[0].0, LogicalWindowId(1));
    assert_rect_approx(p_close[0].1, Rect::new(0.0, 0.0, w0, 800.0));
    assert_eq!(p_close[1].0, LogicalWindowId(3));
    assert_rect_approx(p_close[1].1, Rect::new(w0, 0.0, 1000.0 - w0, 800.0));

    // Closing an already-closed window is idempotent.
    assert!(
        world
            .remove_window(&mut core, LogicalWindowId(2))
            .is_empty()
    );
}

#[test]
fn swap_respects_spine_tree_directions_and_rejects_boundaries() {
    let (mut core, mut world) = single_display_machine(1000.0, 800.0, true);
    for id in 1..=3 {
        world.add_window(&mut core, standard_window(id, 1));
    }

    // Window 1 is in slot 0 (left column): Left has no neighbour.
    let (outcome, effects) = core.handle_command(CoreCommand::new(
        CommandKind::Swap(FocusDirection::Left),
        focus_of(1),
    ));
    assert_eq!(
        outcome,
        CommandOutcome::Rejected(CommandRejection::NoNeighbour)
    );
    assert!(effects.is_empty());

    // Window 1 Right swaps with window 2 (slot 1).
    let (outcome, effects) = core.handle_command(CoreCommand::new(
        CommandKind::Swap(FocusDirection::Right),
        focus_of(1),
    ));
    assert_eq!(outcome, CommandOutcome::Applied { changed: true });
    assert_eq!(
        core.window_chain(SpaceId(1)).unwrap().window_ids(),
        vec![LogicalWindowId(2), LogicalWindowId(1), LogicalWindowId(3)]
    );
    let placed = placed_frames(&effects);
    assert_eq!(placed[0].0, LogicalWindowId(2));
    assert_eq!(placed[1].0, LogicalWindowId(1));

    // Window 1 is now in slot 1 (top-right): Down swaps with window 3 (slot 2).
    let (outcome, _) = core.handle_command(CoreCommand::new(
        CommandKind::Swap(FocusDirection::Down),
        focus_of(1),
    ));
    assert_eq!(outcome, CommandOutcome::Applied { changed: true });
    assert_eq!(
        core.window_chain(SpaceId(1)).unwrap().window_ids(),
        vec![LogicalWindowId(2), LogicalWindowId(3), LogicalWindowId(1)]
    );

    // Window 1 is now in slot 2 (bottom-right): Up swaps back with window 3.
    let (outcome, _) = core.handle_command(CoreCommand::new(
        CommandKind::Swap(FocusDirection::Up),
        focus_of(1),
    ));
    assert_eq!(outcome, CommandOutcome::Applied { changed: true });
    assert_eq!(
        core.window_chain(SpaceId(1)).unwrap().window_ids(),
        vec![LogicalWindowId(2), LogicalWindowId(1), LogicalWindowId(3)]
    );
}

#[test]
fn adjust_layout_ratio_handles_first_and_last_child_and_resets() {
    let (mut core, mut world) = single_display_machine(1000.0, 800.0, true);
    world.add_window(&mut core, standard_window(1, 1));

    // Single window has no ratio neighbour.
    let (outcome, effects) = core.handle_command(CoreCommand::new(
        CommandKind::AdjustLayoutRatio(LayoutRatioAction::Grow),
        focus_of(1),
    ));
    assert_eq!(
        outcome,
        CommandOutcome::Rejected(CommandRejection::NoNeighbour)
    );
    assert!(effects.is_empty());

    world.add_window(&mut core, standard_window(2, 1));

    // Set exact 0.5 via SetSlotProfileRatio.
    let (outcome, effects) = core.handle_command(CoreCommand::new(
        CommandKind::SetSlotProfileRatio {
            slot: 0,
            ratio: 0.5,
        },
        FocusSnapshot::default(),
    ));
    assert_eq!(outcome, CommandOutcome::Applied { changed: true });
    let placed = placed_frames(&effects);
    assert_rect_approx(placed[0].1, Rect::new(0.0, 0.0, 500.0, 800.0));
    assert_rect_approx(placed[1].1, Rect::new(500.0, 0.0, 500.0, 800.0));

    // Grow on window 2 (second child of slot 0) grows window 2 from 0.5 -> 0.55,
    // which shrinks slot 0's stored first-child ratio to 0.45.
    let (outcome, effects) = core.handle_command(CoreCommand::new(
        CommandKind::AdjustLayoutRatio(LayoutRatioAction::Grow),
        focus_of(2),
    ));
    assert_eq!(outcome, CommandOutcome::Applied { changed: true });
    let placed = placed_frames(&effects);
    assert_rect_approx(placed[0].1, Rect::new(0.0, 0.0, 450.0, 800.0));
    assert_rect_approx(placed[1].1, Rect::new(450.0, 0.0, 550.0, 800.0));

    // Reset restores golden ratio; repeating Reset is idempotent without clobbering snapshot.
    let (outcome, _) = core.handle_command(CoreCommand::new(
        CommandKind::ResetSlotProfile,
        FocusSnapshot::default(),
    ));
    assert_eq!(outcome, CommandOutcome::Applied { changed: true });
    assert!((core.slot_profile(SpaceId(1)).unwrap().ratio(0) - DEFAULT_SLOT_RATIO).abs() < 1e-9);

    let (outcome, effects) = core.handle_command(CoreCommand::new(
        CommandKind::ResetSlotProfile,
        FocusSnapshot::default(),
    ));
    assert_eq!(outcome, CommandOutcome::Applied { changed: false });
    assert!(effects.is_empty());

    let (outcome, _) = core.handle_command(CoreCommand::new(
        CommandKind::UndoSlotProfileReset,
        FocusSnapshot::default(),
    ));
    assert_eq!(outcome, CommandOutcome::Applied { changed: true });
    assert!((core.slot_profile(SpaceId(1)).unwrap().ratio(0) - 0.45).abs() < 1e-9);

    // Invalid ratio is rejected.
    let (outcome, effects) = core.handle_command(CoreCommand::new(
        CommandKind::SetSlotProfileRatio {
            slot: 0,
            ratio: 1.0,
        },
        FocusSnapshot::default(),
    ));
    assert_eq!(
        outcome,
        CommandOutcome::Rejected(CommandRejection::InvalidTarget)
    );
    assert!(effects.is_empty());
}

#[test]
fn focus_dependent_commands_fail_closed_when_focus_snapshot_is_empty() {
    let (mut core, _world) = single_display_machine(1000.0, 800.0, false);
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
        assert!(
            effects
                .iter()
                .all(|effect| matches!(effect, Effect::Notify(_))),
            "missing focus must never emit non-notification effects"
        );
    }
}

#[test]
fn toggle_tiling_disables_layout_commands_until_reenabled() {
    let (mut core, mut world) = single_display_machine(1000.0, 800.0, true);
    world.add_window(&mut core, standard_window(1, 1));

    let (outcome, effects) = core.handle_command(CoreCommand::new(
        CommandKind::ToggleTiling,
        FocusSnapshot::default(),
    ));
    assert_eq!(outcome, CommandOutcome::Applied { changed: true });
    assert_eq!(
        effects,
        vec![Effect::Notify(Notification::info("TILING OFF"))]
    );
    assert!(!core.is_tiling_enabled());

    let (outcome, effects) = core.handle_command(CoreCommand::new(
        CommandKind::Swap(FocusDirection::Left),
        focus_of(1),
    ));
    assert_eq!(
        outcome,
        CommandOutcome::Rejected(CommandRejection::Disabled)
    );
    assert!(effects.is_empty());

    // Re-enabling tiling emits the full-target layout for the active Space.
    let (outcome, effects) = core.handle_command(CoreCommand::new(
        CommandKind::ToggleTiling,
        FocusSnapshot::default(),
    ));
    assert_eq!(outcome, CommandOutcome::Applied { changed: true });
    assert_eq!(placed_frames(&effects).len(), 1);
}

#[test]
fn effect_variants_cover_all_semantic_intents() {
    let effects = vec![
        Effect::Place {
            id: LogicalWindowId(1),
            frame: Rect::new(0.0, 0.0, 720.0, 900.0),
            slot: Rect::new(0.0, 0.0, 720.0, 900.0),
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

#[test]
fn insert_focused_and_insert_window_reorder_chain_and_reject_invalid_targets() {
    let (mut core, mut world) = single_display_machine(1000.0, 800.0, true);
    for id in [1, 2, 3] {
        world.add_window(&mut core, standard_window(id, 1));
    }

    // Move focused window 3 to First edge -> [3, 1, 2].
    let (outcome, effects) = core.handle_command(CoreCommand::new(
        CommandKind::InsertFocused(ChainEdge::First),
        focus_of(3),
    ));
    assert_eq!(outcome, CommandOutcome::Applied { changed: true });
    assert_eq!(
        core.window_chain(SpaceId(1)).unwrap().window_ids(),
        vec![LogicalWindowId(3), LogicalWindowId(1), LogicalWindowId(2)]
    );
    assert_eq!(placed_frames(&effects).len(), 3);

    // Inserting already-at-First is a no-op with no Place writes.
    let (outcome, effects) = core.handle_command(CoreCommand::new(
        CommandKind::InsertFocused(ChainEdge::First),
        focus_of(3),
    ));
    assert_eq!(outcome, CommandOutcome::Applied { changed: false });
    assert!(effects.is_empty());

    // Explicit InsertWindow moves window 3 to slot 2 -> [1, 2, 3].
    let (outcome, effects) = core.handle_command(CoreCommand::new(
        CommandKind::InsertWindow {
            window_id: LogicalWindowId(3),
            slot: 2,
        },
        FocusSnapshot::default(),
    ));
    assert_eq!(outcome, CommandOutcome::Applied { changed: true });
    assert_eq!(
        core.window_chain(SpaceId(1)).unwrap().window_ids(),
        vec![LogicalWindowId(1), LogicalWindowId(2), LogicalWindowId(3)]
    );
    assert_eq!(placed_frames(&effects).len(), 3);

    // Out-of-range slot and unknown window are rejected before mutation.
    let (outcome, effects) = core.handle_command(CoreCommand::new(
        CommandKind::InsertWindow {
            window_id: LogicalWindowId(1),
            slot: 9,
        },
        FocusSnapshot::default(),
    ));
    assert_eq!(
        outcome,
        CommandOutcome::Rejected(CommandRejection::InvalidTarget)
    );
    assert!(effects.is_empty());

    let (outcome, effects) = core.handle_command(CoreCommand::new(
        CommandKind::InsertWindow {
            window_id: LogicalWindowId(99),
            slot: 0,
        },
        FocusSnapshot::default(),
    ));
    assert_eq!(
        outcome,
        CommandOutcome::Rejected(CommandRejection::InvalidTarget)
    );
    assert!(effects.is_empty());
}

#[test]
fn apply_facts_is_idempotent_on_repeated_identical_snapshots() {
    let (mut core, world) = single_display_machine(1000.0, 800.0, true);
    let snapshot = WorldFacts {
        windows: vec![standard_window(1, 1), standard_window(2, 1)],
        focus: Some(LogicalWindowId(1)),
        displays: world.facts.displays,
    };

    let first = core.apply_facts(&snapshot);
    assert_eq!(placed_frames(&first).len(), 2);

    // Feeding the exact same WorldFacts a second time must return zero effects.
    let second = core.apply_facts(&snapshot);
    assert!(second.is_empty());

    // Subsequent snapshot with origin downgraded to Existing is also a no-op.
    let mut existing_snapshot = snapshot;
    for win in &mut existing_snapshot.windows {
        win.origin = WindowOrigin::Existing;
    }
    assert!(core.apply_facts(&existing_snapshot).is_empty());
}

#[test]
fn apply_facts_window_origin_controls_chain_insertion_position() {
    let (mut core, mut world) = single_display_machine(1000.0, 800.0, true);
    world.add_window(&mut core, standard_window(1, 1));
    world.add_window(&mut core, standard_window(2, 1));
    world.add_window(&mut core, standard_window(3, 1));
    assert_eq!(
        core.window_chain(SpaceId(1)).unwrap().window_ids(),
        vec![LogicalWindowId(1), LogicalWindowId(2), LogicalWindowId(3)]
    );

    // Focus window 1, then add window 4 with origin Appeared -> inserts after focus (slot 1).
    world.set_focus(&mut core, Some(LogicalWindowId(1)));
    let mut appeared = standard_window(4, 1);
    appeared.origin = WindowOrigin::Appeared;
    world.add_window(&mut core, appeared);
    assert_eq!(
        core.window_chain(SpaceId(1)).unwrap().window_ids(),
        vec![
            LogicalWindowId(1),
            LogicalWindowId(4),
            LogicalWindowId(2),
            LogicalWindowId(3),
        ]
    );

    // Add window 5 with origin Migrated while window 1 is focused -> appends at end.
    let mut migrated = standard_window(5, 1);
    migrated.origin = WindowOrigin::Migrated;
    world.add_window(&mut core, migrated);
    assert_eq!(
        core.window_chain(SpaceId(1)).unwrap().window_ids(),
        vec![
            LogicalWindowId(1),
            LogicalWindowId(4),
            LogicalWindowId(2),
            LogicalWindowId(3),
            LogicalWindowId(5),
        ]
    );

    // Remove window 2 (slot 2) and restore it with origin Restored -> reclaims slot 2.
    world.remove_window(&mut core, LogicalWindowId(2));
    assert_eq!(
        core.window_chain(SpaceId(1)).unwrap().window_ids(),
        vec![
            LogicalWindowId(1),
            LogicalWindowId(4),
            LogicalWindowId(3),
            LogicalWindowId(5),
        ]
    );
    let mut restored = standard_window(2, 1);
    restored.origin = WindowOrigin::Restored;
    world.add_window(&mut core, restored);
    assert_eq!(
        core.window_chain(SpaceId(1)).unwrap().window_ids(),
        vec![
            LogicalWindowId(1),
            LogicalWindowId(4),
            LogicalWindowId(2),
            LogicalWindowId(3),
            LogicalWindowId(5),
        ]
    );
}

#[test]
fn apply_facts_records_focus_changes_in_mru_history() {
    let (mut core, mut world) = single_display_machine(1000.0, 800.0, true);
    world.add_window(&mut core, standard_window(1, 1));
    world.add_window(&mut core, standard_window(2, 1));
    world.add_window(&mut core, standard_window(3, 1));

    assert!(
        world
            .set_focus(&mut core, Some(LogicalWindowId(2)))
            .is_empty()
    );
    assert!(
        world
            .set_focus(&mut core, Some(LogicalWindowId(3)))
            .is_empty()
    );
    assert!(
        world
            .set_focus(&mut core, Some(LogicalWindowId(1)))
            .is_empty()
    );
    assert_eq!(
        core.mru_history(SpaceId(1)),
        Some(&[LogicalWindowId(1), LogicalWindowId(3), LogicalWindowId(2)][..])
    );

    // Repeating the same focus snapshot is idempotent and preserves MRU order.
    assert!(world.apply(&mut core).is_empty());
    assert_eq!(
        core.mru_history(SpaceId(1)),
        Some(&[LogicalWindowId(1), LogicalWindowId(3), LogicalWindowId(2)][..])
    );
}

#[test]
fn constraints_change_reemits_place_and_jitter_is_ignored() {
    let (mut core, mut world) = single_display_machine(1000.0, 800.0, true);
    let initial = world.add_window(&mut core, standard_window(1, 1));
    assert!(matches!(
        initial.as_slice(),
        [Effect::Place { frame, slot, .. }] if *frame == *slot
    ));

    let mut constrained = standard_window(1, 1);
    constrained.constraints = crate::SizeConstraints {
        min: None,
        max: Some(crate::Size::new(400.0, 800.0)),
    };
    let changed = world.update_window(&mut core, constrained.clone());
    assert!(matches!(
        changed.as_slice(),
        [Effect::Place { id, frame, slot, .. }]
            if *id == LogicalWindowId(1)
                && *slot == Rect::new(0.0, 0.0, 1000.0, 800.0)
                && *frame == Rect::new(300.0, 0.0, 400.0, 800.0)
    ));

    // Jitter within tolerance is not a constraint change and yields no Effect.
    let mut jittered = constrained.clone();
    jittered.constraints.max = Some(crate::Size::new(401.0, 800.0));
    assert!(world.update_window(&mut core, jittered).is_empty());

    // A significant constraint change triggers a new Place.
    let mut resized = constrained;
    resized.constraints.max = Some(crate::Size::new(300.0, 800.0));
    let changed_again = world.update_window(&mut core, resized);
    assert!(matches!(
        changed_again.as_slice(),
        [Effect::Place { frame, .. }] if *frame == Rect::new(350.0, 0.0, 300.0, 800.0)
    ));

    // Repeating the same facts snapshot remains idempotent.
    assert!(world.apply(&mut core).is_empty());
}
