use super::{
    ChainEdge, CommandKind, CommandOutcome, CommandRejection, CoreCommand, CoreEvent,
    CoreLayoutParams, CoreMachine, DisplayTopology, Effect, FocusSnapshot, FullscreenAction,
    LayoutRatioAction, Notification, NotificationLevel, WindowFacts,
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
    }
}

fn single_display_machine(width: f64, height: f64, zero_padding: bool) -> CoreMachine {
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
    let display = DisplayTopology {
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
            Effect::Place { id, frame } => Some((*id, *frame)),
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
        !core
            .handle_event(CoreEvent::WindowAppeared {
                facts: facts.clone(),
            })
            .is_empty()
    );
    assert_eq!(core.window_facts(LogicalWindowId(42)), Some(&facts));

    let mut updated = facts;
    updated.title = Some("Updated".into());
    assert!(
        !core
            .handle_event(CoreEvent::WindowFactsChanged {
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
fn open_and_close_windows_emit_full_target_spine_tree_placements() {
    let mut core = single_display_machine(1000.0, 800.0, true);

    // 1 window fills the entire visible frame.
    let e1 = core.handle_event(CoreEvent::WindowAppeared {
        facts: standard_window(1, 1),
    });
    let p1 = placed_frames(&e1);
    assert_eq!(p1.len(), 1);
    assert_eq!(p1[0].0, LogicalWindowId(1));
    assert_rect_approx(p1[0].1, Rect::new(0.0, 0.0, 1000.0, 800.0));

    // Duplicate WindowAppeared is idempotent (no redundant effects).
    assert!(
        core.handle_event(CoreEvent::WindowAppeared {
            facts: standard_window(1, 1),
        })
        .is_empty()
    );

    // 2 windows split horizontally by DEFAULT_SLOT_RATIO.
    let e2 = core.handle_event(CoreEvent::WindowAppeared {
        facts: standard_window(2, 1),
    });
    let p2 = placed_frames(&e2);
    assert_eq!(p2.len(), 2);
    let w0 = 1000.0 * DEFAULT_SLOT_RATIO;
    assert_eq!(p2[0].0, LogicalWindowId(1));
    assert_rect_approx(p2[0].1, Rect::new(0.0, 0.0, w0, 800.0));
    assert_eq!(p2[1].0, LogicalWindowId(2));
    assert_rect_approx(p2[1].1, Rect::new(w0, 0.0, 1000.0 - w0, 800.0));

    // 3 windows split the right column vertically by DEFAULT_SLOT_RATIO.
    let e3 = core.handle_event(CoreEvent::WindowAppeared {
        facts: standard_window(3, 1),
    });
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
    let e_close = core.handle_event(CoreEvent::WindowClosed {
        id: LogicalWindowId(2),
    });
    let p_close = placed_frames(&e_close);
    assert_eq!(p_close.len(), 2);
    assert_eq!(p_close[0].0, LogicalWindowId(1));
    assert_rect_approx(p_close[0].1, Rect::new(0.0, 0.0, w0, 800.0));
    assert_eq!(p_close[1].0, LogicalWindowId(3));
    assert_rect_approx(p_close[1].1, Rect::new(w0, 0.0, 1000.0 - w0, 800.0));

    // Closing an already-closed window is idempotent.
    assert!(
        core.handle_event(CoreEvent::WindowClosed {
            id: LogicalWindowId(2),
        })
        .is_empty()
    );
}

#[test]
fn swap_respects_spine_tree_directions_and_rejects_boundaries() {
    let mut core = single_display_machine(1000.0, 800.0, true);
    for id in 1..=3 {
        core.handle_event(CoreEvent::WindowAppeared {
            facts: standard_window(id, 1),
        });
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
    let mut core = single_display_machine(1000.0, 800.0, true);
    core.handle_event(CoreEvent::WindowAppeared {
        facts: standard_window(1, 1),
    });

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

    core.handle_event(CoreEvent::WindowAppeared {
        facts: standard_window(2, 1),
    });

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
    let mut core = single_display_machine(1000.0, 800.0, false);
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
    let mut core = single_display_machine(1000.0, 800.0, true);
    core.handle_event(CoreEvent::WindowAppeared {
        facts: standard_window(1, 1),
    });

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
    let mut core = single_display_machine(1000.0, 800.0, true);
    for id in [1, 2, 3] {
        core.handle_event(CoreEvent::WindowAppeared {
            facts: standard_window(id, 1),
        });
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
