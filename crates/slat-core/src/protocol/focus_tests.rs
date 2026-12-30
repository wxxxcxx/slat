use super::{
    CommandKind, CommandOutcome, CommandRejection, CoreCommand, CoreEvent, CoreLayoutParams,
    CoreMachine, DisplayTopology, Effect, FocusSnapshot, WindowFacts,
};
use crate::{
    DisplayId, DisplayTarget, FocusCommand, FocusDirection, FocusWrapping, LayoutPadding,
    LogicalWindowId, Point, ProcessId, Rect, SpaceId, SpaceInfo, SpaceType, WindowLayer,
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

fn machine_with(wrapping: FocusWrapping, warp_pointer_on_focus: bool) -> CoreMachine {
    let params = CoreLayoutParams {
        space_padding: LayoutPadding {
            top: 0.0,
            bottom: 0.0,
            left: 0.0,
            right: 0.0,
        },
        container_padding: 0.0,
        focus_wrapping: wrapping,
        warp_pointer_on_focus,
        ..CoreLayoutParams::default()
    };
    let mut core = CoreMachine::with_layout_params(params);
    let display = DisplayTopology {
        id: DisplayId("main".into()),
        frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
        visible_frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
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

#[test]
fn directional_focus_navigates_spine_tree_and_respects_focus_wrapping() {
    let mut core = machine_with(FocusWrapping::Off, false);
    for id in 1..=3 {
        core.handle_event(CoreEvent::WindowAppeared {
            facts: standard_window(id, 1),
        });
    }

    // Slot 0 -> Right moves to slot 1 (window 2).
    let (outcome, effects) = core.handle_command(CoreCommand::new(
        CommandKind::Focus(FocusCommand::Right),
        focus_of(1),
    ));
    assert_eq!(outcome, CommandOutcome::Applied { changed: true });
    assert_eq!(
        effects,
        vec![
            Effect::Focus {
                id: LogicalWindowId(2)
            },
            Effect::Raise {
                id: LogicalWindowId(2)
            },
        ]
    );

    // Slot 0 -> Left with FocusWrapping::Off rejects with NoNeighbour.
    let (outcome, effects) = core.handle_command(CoreCommand::new(
        CommandKind::Focus(FocusCommand::Left),
        focus_of(1),
    ));
    assert_eq!(
        outcome,
        CommandOutcome::Rejected(CommandRejection::NoNeighbour)
    );
    assert!(effects.is_empty());

    // With FocusWrapping::On, Slot 0 -> Left wraps to slot 1 (window 2), and
    // Slot 2 -> Right wraps back to slot 0 (window 1).
    let mut wrapping_core = machine_with(FocusWrapping::On, false);
    for id in 1..=3 {
        wrapping_core.handle_event(CoreEvent::WindowAppeared {
            facts: standard_window(id, 1),
        });
    }
    let (outcome, effects) = wrapping_core.handle_command(CoreCommand::new(
        CommandKind::Focus(FocusCommand::Left),
        focus_of(1),
    ));
    assert_eq!(outcome, CommandOutcome::Applied { changed: true });
    assert_eq!(
        effects,
        vec![
            Effect::Focus {
                id: LogicalWindowId(2)
            },
            Effect::Raise {
                id: LogicalWindowId(2)
            },
        ]
    );

    let (outcome, effects) = wrapping_core.handle_command(CoreCommand::new(
        CommandKind::Focus(FocusCommand::Right),
        focus_of(3),
    ));
    assert_eq!(outcome, CommandOutcome::Applied { changed: true });
    assert_eq!(
        effects,
        vec![
            Effect::Focus {
                id: LogicalWindowId(1)
            },
            Effect::Raise {
                id: LogicalWindowId(1)
            },
        ]
    );

    // With FocusWrapping::Force on 4 windows, Slot 2 -> Left wraps within its
    // inner horizontal split (to Slot 3) rather than climbing to Slot 0.
    let mut force_core = machine_with(FocusWrapping::Force, false);
    for id in 1..=4 {
        force_core.handle_event(CoreEvent::WindowAppeared {
            facts: standard_window(id, 1),
        });
    }
    let (outcome, effects) = force_core.handle_command(CoreCommand::new(
        CommandKind::Focus(FocusCommand::Left),
        focus_of(3),
    ));
    assert_eq!(outcome, CommandOutcome::Applied { changed: true });
    assert_eq!(
        effects,
        vec![
            Effect::Focus {
                id: LogicalWindowId(4)
            },
            Effect::Raise {
                id: LogicalWindowId(4)
            },
        ]
    );
}

#[test]
fn mru_history_drives_entry_fallback_without_caching_authoritative_focus() {
    let mut core = machine_with(FocusWrapping::Off, false);
    for id in 1..=3 {
        core.handle_event(CoreEvent::WindowAppeared {
            facts: standard_window(id, 1),
        });
    }

    // FocusChanged updates per-Space MRU ordering only.
    assert!(
        core.handle_event(CoreEvent::FocusChanged {
            focused: Some(LogicalWindowId(3)),
        })
        .is_empty()
    );
    assert!(
        core.handle_event(CoreEvent::FocusChanged {
            focused: Some(LogicalWindowId(2)),
        })
        .is_empty()
    );
    assert_eq!(
        core.mru_history(SpaceId(1)),
        Some(&[LogicalWindowId(2), LogicalWindowId(3)][..])
    );

    // Focus-dependent commands STILL fail closed when the live snapshot has no
    // focused window — MRU is never substituted for authoritative focus truth.
    let (outcome, effects) = core.handle_command(CoreCommand::new(
        CommandKind::Swap(FocusDirection::Left),
        FocusSnapshot::default(),
    ));
    assert_eq!(
        outcome,
        CommandOutcome::Rejected(CommandRejection::NoFocusedWindow)
    );
    assert!(effects.is_empty());

    // Entry-point Focus when no window is focused falls back to the MRU head.
    let (outcome, effects) = core.handle_command(CoreCommand::new(
        CommandKind::Focus(FocusCommand::Next),
        FocusSnapshot::default(),
    ));
    assert_eq!(outcome, CommandOutcome::Applied { changed: true });
    assert_eq!(
        effects,
        vec![
            Effect::Focus {
                id: LogicalWindowId(2)
            },
            Effect::Raise {
                id: LogicalWindowId(2)
            },
        ]
    );

    // Closing the MRU head advances fallback to the next MRU window (3).
    core.handle_event(CoreEvent::WindowClosed {
        id: LogicalWindowId(2),
    });
    let (outcome, effects) = core.handle_command(CoreCommand::new(
        CommandKind::Focus(FocusCommand::Left),
        FocusSnapshot::default(),
    ));
    assert_eq!(outcome, CommandOutcome::Applied { changed: true });
    assert_eq!(
        effects,
        vec![
            Effect::Focus {
                id: LogicalWindowId(3)
            },
            Effect::Raise {
                id: LogicalWindowId(3)
            },
        ]
    );
}

#[test]
fn warp_pointer_on_focus_emits_slot_center_when_enabled() {
    let mut core = machine_with(FocusWrapping::Off, true);
    core.handle_event(CoreEvent::WindowAppeared {
        facts: standard_window(1, 1),
    });
    core.handle_event(CoreEvent::WindowAppeared {
        facts: standard_window(2, 1),
    });

    let (outcome, effects) = core.handle_command(CoreCommand::new(
        CommandKind::Focus(FocusCommand::Right),
        focus_of(1),
    ));
    assert_eq!(outcome, CommandOutcome::Applied { changed: true });
    assert_eq!(effects.len(), 3);
    assert_eq!(
        effects[0],
        Effect::Focus {
            id: LogicalWindowId(2)
        }
    );
    assert_eq!(
        effects[1],
        Effect::Raise {
            id: LogicalWindowId(2)
        }
    );
    match effects[2] {
        Effect::WarpPointer { point } => {
            // Second slot occupies [w0, 1000] x [0, 800].
            assert!(point.x > 500.0 && point.x < 1000.0);
            assert!((point.y - 400.0).abs() < 1e-6);
        }
        ref other => panic!("expected WarpPointer, got {other:?}"),
    }
}

#[test]
fn focus_display_activates_mru_window_or_warps_pointer_for_empty_and_fullscreen_displays() {
    let mut core = CoreMachine::with_layout_params(CoreLayoutParams {
        space_padding: LayoutPadding {
            top: 0.0,
            bottom: 0.0,
            left: 0.0,
            right: 0.0,
        },
        container_padding: 0.0,
        ..CoreLayoutParams::default()
    });
    let left_display = DisplayTopology {
        id: DisplayId("left".into()),
        frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
        visible_frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
        menu_bar_height: 0.0,
        spaces: vec![SpaceInfo {
            id: SpaceId(1),
            kind: SpaceType::UserDesktop,
        }],
        current_space: Some(SpaceId(1)),
        name: "Left".into(),
        is_active: true,
    };
    let right_display = DisplayTopology {
        id: DisplayId("right".into()),
        frame: Rect::new(1000.0, 0.0, 1000.0, 800.0),
        visible_frame: Rect::new(1000.0, 0.0, 1000.0, 800.0),
        menu_bar_height: 0.0,
        spaces: vec![SpaceInfo {
            id: SpaceId(2),
            kind: SpaceType::UserDesktop,
        }],
        current_space: Some(SpaceId(2)),
        name: "Right".into(),
        is_active: false,
    };
    let fs_display = DisplayTopology {
        id: DisplayId("fs".into()),
        frame: Rect::new(2000.0, 0.0, 1000.0, 800.0),
        visible_frame: Rect::new(2000.0, 0.0, 1000.0, 800.0),
        menu_bar_height: 0.0,
        spaces: vec![SpaceInfo {
            id: SpaceId(3),
            kind: SpaceType::FullscreenApp,
        }],
        current_space: Some(SpaceId(3)),
        name: "Fullscreen".into(),
        is_active: false,
    };

    core.handle_event(CoreEvent::TopologyChanged {
        displays: vec![left_display, right_display, fs_display],
        active_display: Some(DisplayId("left".into())),
    });
    core.handle_event(CoreEvent::VisibleSpacesChanged {
        visible_spaces: vec![SpaceId(1), SpaceId(2), SpaceId(3)],
        active_space: Some(SpaceId(1)),
    });
    core.handle_event(CoreEvent::WindowAppeared {
        facts: standard_window(1, 1),
    });

    // Focusing empty right display warps pointer to its visible_frame center.
    let (outcome, effects) = core.handle_command(CoreCommand::new(
        CommandKind::FocusDisplay(DisplayTarget::Direction(FocusDirection::Right)),
        focus_of(1),
    ));
    assert_eq!(outcome, CommandOutcome::Applied { changed: true });
    assert_eq!(core.active_display(), Some(&DisplayId("right".into())));
    assert_eq!(core.active_space(), Some(SpaceId(2)));
    assert_eq!(
        effects,
        vec![Effect::WarpPointer {
            point: Point::new(1500.0, 400.0),
        }]
    );

    // Add two windows on Space 2 and record MRU for window 22.
    core.handle_event(CoreEvent::WindowAppeared {
        facts: standard_window(21, 2),
    });
    core.handle_event(CoreEvent::WindowAppeared {
        facts: standard_window(22, 2),
    });
    core.handle_event(CoreEvent::FocusChanged {
        focused: Some(LogicalWindowId(22)),
    });

    // Focusing left then back to right activates window 22 (MRU on Space 2).
    let (outcome, effects) = core.handle_command(CoreCommand::new(
        CommandKind::FocusDisplay(DisplayTarget::Direction(FocusDirection::Left)),
        focus_of(22),
    ));
    assert_eq!(outcome, CommandOutcome::Applied { changed: true });
    assert_eq!(
        effects,
        vec![
            Effect::Focus {
                id: LogicalWindowId(1)
            },
            Effect::Raise {
                id: LogicalWindowId(1)
            },
        ]
    );

    let (outcome, effects) = core.handle_command(CoreCommand::new(
        CommandKind::FocusDisplay(DisplayTarget::Direction(FocusDirection::Right)),
        focus_of(1),
    ));
    assert_eq!(outcome, CommandOutcome::Applied { changed: true });
    assert_eq!(
        effects,
        vec![
            Effect::Focus {
                id: LogicalWindowId(22)
            },
            Effect::Raise {
                id: LogicalWindowId(22)
            },
        ]
    );

    // Focusing the fullscreen display warps pointer and leaves active_space at Space 2.
    let (outcome, effects) = core.handle_command(CoreCommand::new(
        CommandKind::FocusDisplay(DisplayTarget::Direction(FocusDirection::Right)),
        focus_of(22),
    ));
    assert_eq!(outcome, CommandOutcome::Applied { changed: true });
    assert_eq!(core.active_display(), Some(&DisplayId("fs".into())));
    assert_eq!(core.active_space(), Some(SpaceId(2)));
    assert_eq!(
        effects,
        vec![Effect::WarpPointer {
            point: Point::new(2500.0, 400.0),
        }]
    );

    // No display to the right of fullscreen display -> Rejected(NoNeighbour).
    let (outcome, effects) = core.handle_command(CoreCommand::new(
        CommandKind::FocusDisplay(DisplayTarget::Direction(FocusDirection::Right)),
        FocusSnapshot::default(),
    ));
    assert_eq!(
        outcome,
        CommandOutcome::Rejected(CommandRejection::NoNeighbour)
    );
    assert!(effects.is_empty());
}
