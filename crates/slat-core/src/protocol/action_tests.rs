//! Pure state-machine tests for window/application actions (`CloseWindow`,
//! `QuitApp`, `Fullscreen`, `Minimize`) and global tiling toggle (`ToggleTiling`).

use super::{
    CommandKind, CommandOutcome, CommandRejection, CoreCommand, CoreEvent, CoreLayoutParams,
    CoreMachine, DisplayTopology, Effect, FocusSnapshot, FullscreenAction, Notification,
    NotificationLevel, WindowFacts,
};
use crate::{
    DisplayId, LayoutPadding, LogicalWindowId, ProcessId, Rect, SpaceId, SpaceInfo, SpaceType,
    WindowLayer,
};

fn single_display_machine() -> CoreMachine {
    let mut core = CoreMachine::with_layout_params(CoreLayoutParams {
        space_padding: LayoutPadding::default(),
        container_padding: 0.0,
        ..CoreLayoutParams::default()
    })
    .with_protected_pid(ProcessId(9999));
    let space = SpaceId(1);
    let frame = Rect::new(0.0, 0.0, 1000.0, 800.0);
    core.handle_event(CoreEvent::TopologyChanged {
        displays: vec![DisplayTopology {
            id: DisplayId("main".into()),
            frame,
            visible_frame: frame,
            menu_bar_height: 24.0,
            spaces: vec![SpaceInfo {
                id: space,
                kind: SpaceType::UserDesktop,
            }],
            current_space: Some(space),
            name: "Main".into(),
            is_active: true,
        }],
        active_display: Some(DisplayId("main".into())),
    });
    core.handle_event(CoreEvent::VisibleSpacesChanged {
        visible_spaces: vec![space],
        active_space: Some(space),
    });
    core
}

fn standard_window(id: u64, space: u64) -> WindowFacts {
    WindowFacts {
        id: LogicalWindowId(id),
        pid: ProcessId(100 + id as i32),
        space: SpaceId(space),
        bundle_id: Some("com.example.app".into()),
        app_name: Some("Example".into()),
        title: Some(format!("Window {id}")),
        subrole: None,
        layer: WindowLayer::Normal,
        is_standard: true,
        is_resizable: true,
        has_titlebar: true,
        is_minimized: false,
        is_full_screen: false,
        is_hidden: false,
    }
}

fn focus_window(id: u64) -> FocusSnapshot {
    FocusSnapshot {
        window: Some(LogicalWindowId(id)),
        ..FocusSnapshot::default()
    }
}

#[test]
fn close_window_emits_close_effect_and_rejects_missing_focus_with_warning() {
    let mut core = single_display_machine();
    core.handle_event(CoreEvent::WindowAppeared {
        facts: standard_window(1, 1),
    });

    // Missing live focus fails closed and emits warning notification.
    let (outcome, effects) = core.handle_command(CoreCommand::new(
        CommandKind::CloseWindow,
        FocusSnapshot::default(),
    ));
    assert_eq!(
        outcome,
        CommandOutcome::Rejected(CommandRejection::NoFocusedWindow)
    );
    assert_eq!(
        effects,
        vec![Effect::Notify(Notification::warning("No focused window"))]
    );

    // Focused window (even when tiling is paused) emits Effect::Close.
    core.handle_command(CoreCommand::new(
        CommandKind::ToggleTiling,
        FocusSnapshot::default(),
    ));
    assert!(!core.is_tiling_enabled());

    let (outcome, effects) =
        core.handle_command(CoreCommand::new(CommandKind::CloseWindow, focus_window(1)));
    assert_eq!(outcome, CommandOutcome::Applied { changed: true });
    assert_eq!(
        effects,
        vec![Effect::Close {
            id: LogicalWindowId(1)
        }]
    );
}

#[test]
fn quit_app_terminates_regular_apps_and_rejects_protected_or_missing_apps() {
    let mut core = single_display_machine();

    // Missing frontmost app -> NoFrontmostApp + warning toast.
    let (outcome, effects) = core.handle_command(CoreCommand::new(
        CommandKind::QuitApp,
        FocusSnapshot::default(),
    ));
    assert_eq!(
        outcome,
        CommandOutcome::Rejected(CommandRejection::NoFrontmostApp)
    );
    assert_eq!(
        effects,
        vec![Effect::Notify(Notification::warning(
            "No active app to quit"
        ))]
    );

    // Finder is protected (case-insensitive).
    let finder = FocusSnapshot {
        frontmost_pid: Some(ProcessId(50)),
        frontmost_bundle_id: Some("com.apple.Finder".into()),
        ..FocusSnapshot::default()
    };
    let (outcome, effects) = core.handle_command(CoreCommand::new(CommandKind::QuitApp, finder));
    assert_eq!(
        outcome,
        CommandOutcome::Rejected(CommandRejection::Protected)
    );
    assert_eq!(
        effects,
        vec![Effect::Notify(Notification::warning(
            "Protected app cannot be quit"
        ))]
    );

    // Daemon PID is protected.
    let self_pid = FocusSnapshot {
        frontmost_pid: Some(ProcessId(9999)),
        frontmost_bundle_id: Some("com.other.unknown".into()),
        ..FocusSnapshot::default()
    };
    let (outcome, _) = core.handle_command(CoreCommand::new(CommandKind::QuitApp, self_pid));
    assert_eq!(
        outcome,
        CommandOutcome::Rejected(CommandRejection::Protected)
    );

    // SlatApp bundle ID or executable name is protected.
    let slat_exec = FocusSnapshot {
        frontmost_pid: Some(ProcessId(77)),
        frontmost_executable_name: Some("SlatApp".into()),
        ..FocusSnapshot::default()
    };
    let (outcome, _) = core.handle_command(CoreCommand::new(CommandKind::QuitApp, slat_exec));
    assert_eq!(
        outcome,
        CommandOutcome::Rejected(CommandRejection::Protected)
    );

    // Regular menu-bar-only app (no focused window) succeeds even when tiling is off.
    core.handle_command(CoreCommand::new(
        CommandKind::ToggleTiling,
        FocusSnapshot::default(),
    ));
    let regular = FocusSnapshot {
        window: None,
        frontmost_pid: Some(ProcessId(420)),
        frontmost_bundle_id: Some("com.example.editor".into()),
        frontmost_executable_name: Some("Editor".into()),
        ..FocusSnapshot::default()
    };
    let (outcome, effects) = core.handle_command(CoreCommand::new(CommandKind::QuitApp, regular));
    assert_eq!(outcome, CommandOutcome::Applied { changed: true });
    assert_eq!(
        effects,
        vec![Effect::QuitApp {
            pid: ProcessId(420)
        }]
    );
}

#[test]
fn fullscreen_enter_exit_and_toggle_respect_window_and_snapshot_state() {
    let mut core = single_display_machine();
    core.handle_event(CoreEvent::WindowAppeared {
        facts: standard_window(1, 1),
    });

    // Exit when not fullscreen -> AlreadyInState, no warning toast.
    let (outcome, effects) = core.handle_command(CoreCommand::new(
        CommandKind::Fullscreen(FullscreenAction::Exit),
        focus_window(1),
    ));
    assert_eq!(
        outcome,
        CommandOutcome::Rejected(CommandRejection::AlreadyInState)
    );
    assert!(effects.is_empty());

    // Enter when not fullscreen -> Effect::Fullscreen { enter: true }.
    let (outcome, effects) = core.handle_command(CoreCommand::new(
        CommandKind::Fullscreen(FullscreenAction::Enter),
        focus_window(1),
    ));
    assert_eq!(outcome, CommandOutcome::Applied { changed: true });
    assert_eq!(
        effects,
        vec![Effect::Fullscreen {
            id: LogicalWindowId(1),
            enter: true
        }]
    );

    // Update window facts to fullscreen: Enter now rejects AlreadyInState, Exit & Toggle exit.
    let mut fs_win = standard_window(1, 1);
    fs_win.is_full_screen = true;
    core.handle_event(CoreEvent::WindowFactsChanged { facts: fs_win });

    let (outcome, effects) = core.handle_command(CoreCommand::new(
        CommandKind::Fullscreen(FullscreenAction::Enter),
        focus_window(1),
    ));
    assert_eq!(
        outcome,
        CommandOutcome::Rejected(CommandRejection::AlreadyInState)
    );
    assert!(effects.is_empty());

    let (outcome, effects) = core.handle_command(CoreCommand::new(
        CommandKind::Fullscreen(FullscreenAction::Toggle),
        focus_window(1),
    ));
    assert_eq!(outcome, CommandOutcome::Applied { changed: true });
    assert_eq!(
        effects,
        vec![Effect::Fullscreen {
            id: LogicalWindowId(1),
            enter: false
        }]
    );

    // Unmanaged window whose fullscreen state is supplied via FocusSnapshot override.
    let unmanaged_fs = FocusSnapshot {
        window: Some(LogicalWindowId(99)),
        focused_is_full_screen: Some(true),
        ..FocusSnapshot::default()
    };
    let (outcome, effects) = core.handle_command(CoreCommand::new(
        CommandKind::Fullscreen(FullscreenAction::Exit),
        unmanaged_fs,
    ));
    assert_eq!(outcome, CommandOutcome::Applied { changed: true });
    assert_eq!(
        effects,
        vec![Effect::Fullscreen {
            id: LogicalWindowId(99),
            enter: false
        }]
    );
}

#[test]
fn minimize_emits_effect_and_rejects_already_minimized_or_missing_focus() {
    let mut core = single_display_machine();
    core.handle_event(CoreEvent::WindowAppeared {
        facts: standard_window(1, 1),
    });

    let (outcome, effects) = core.handle_command(CoreCommand::new(
        CommandKind::Minimize,
        FocusSnapshot::default(),
    ));
    assert_eq!(
        outcome,
        CommandOutcome::Rejected(CommandRejection::NoFocusedWindow)
    );
    assert_eq!(
        effects,
        vec![Effect::Notify(Notification::warning("No focused window"))]
    );

    let (outcome, effects) =
        core.handle_command(CoreCommand::new(CommandKind::Minimize, focus_window(1)));
    assert_eq!(outcome, CommandOutcome::Applied { changed: true });
    assert_eq!(
        effects,
        vec![Effect::Minimize {
            id: LogicalWindowId(1)
        }]
    );

    // Already minimized -> AlreadyInState.
    let mut minimized = standard_window(1, 1);
    minimized.is_minimized = true;
    core.handle_event(CoreEvent::WindowFactsChanged { facts: minimized });
    let (outcome, effects) =
        core.handle_command(CoreCommand::new(CommandKind::Minimize, focus_window(1)));
    assert_eq!(
        outcome,
        CommandOutcome::Rejected(CommandRejection::AlreadyInState)
    );
    assert!(effects.is_empty());
}

#[test]
fn toggle_tiling_roundtrip_exits_maximize_and_emits_mode_notifications() {
    let mut core = single_display_machine();
    core.handle_event(CoreEvent::WindowAppeared {
        facts: standard_window(1, 1),
    });
    core.handle_event(CoreEvent::WindowAppeared {
        facts: standard_window(2, 1),
    });
    core.handle_command(CoreCommand::new(CommandKind::Maximize, focus_window(1)));
    assert_eq!(core.maximized_window(SpaceId(1)), Some(LogicalWindowId(1)));

    // Toggle OFF exits Maximize and emits TILING OFF info notification.
    let (outcome, effects) = core.handle_command(CoreCommand::new(
        CommandKind::ToggleTiling,
        FocusSnapshot::default(),
    ));
    assert_eq!(outcome, CommandOutcome::Applied { changed: true });
    assert!(!core.is_tiling_enabled());
    assert_eq!(core.maximized_window(SpaceId(1)), None);
    assert!(effects.contains(&Effect::Notify(Notification {
        level: NotificationLevel::Info,
        title: "TILING OFF".into(),
        detail: None,
    })));

    // Toggle ON re-tiles the active Space and emits TILING ON info notification.
    let (outcome, effects) = core.handle_command(CoreCommand::new(
        CommandKind::ToggleTiling,
        FocusSnapshot::default(),
    ));
    assert_eq!(outcome, CommandOutcome::Applied { changed: true });
    assert!(core.is_tiling_enabled());
    let placed_count = effects
        .iter()
        .filter(|e| matches!(e, Effect::Place { .. }))
        .count();
    assert_eq!(placed_count, 2);
    assert!(effects.contains(&Effect::Notify(Notification {
        level: NotificationLevel::Info,
        title: "TILING ON".into(),
        detail: None,
    })));
}
