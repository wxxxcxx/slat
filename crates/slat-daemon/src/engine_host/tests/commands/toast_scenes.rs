//! The remaining Toast scenes (`.scratch/toast/spec.md` scenes 3–6).
//!
//! Every test drives one command through `EngineHost::execute` or its own
//! effect entry and reads the recorded Toast: the hint describes the state the
//! command actually reached, and a refused command sends nothing. The
//! Space-switch scene lives in `space::toast`.

use super::super::*;

fn recording_host() -> (
    EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    Rc<RefCell<TestWorld>>,
    RecordingInteraction,
) {
    let interaction = RecordingInteraction::default();
    let (host, world, _) = host_with_state_components(
        TestStandIns::default().into(),
        Box::new(interaction.clone()),
    );
    (host, world, interaction)
}

/// Forget the hints a setup command drew, so the assertion sees only the
/// scene under test.
fn reset_toasts(interaction: &RecordingInteraction) {
    interaction.toasts.borrow_mut().clear();
}

fn toasts(interaction: &RecordingInteraction) -> Vec<ToastRecord> {
    interaction.toasts.borrow().clone()
}

fn primary_of(text: slat_platform_api::legacy::ToastText) -> String {
    text.primary
}

fn primaries(interaction: &RecordingInteraction) -> Vec<String> {
    toasts(interaction)
        .into_iter()
        .map(|(_, text, _, _)| primary_of(text))
        .collect()
}

/// Focus Window 1 the way the engine resolves a command's focus: a live read
/// of the system, plus the focus event the daemon already observed.
fn focus_window_one(
    host: &mut EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    world: &Rc<RefCell<TestWorld>>,
) {
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    world.borrow_mut().focused_now = Some(WindowId(1));
}

#[test]
fn the_configured_toast_style_reaches_the_presentation_seam() {
    let interaction = RecordingInteraction::default();
    let config = LayoutConfig {
        toast: slat_platform_api::legacy::ToastConfig {
            duration_ms: 1234,
            position: slat_platform_api::legacy::ToastPosition::BottomRight,
            shadow: false,
            stroke: slat_platform_api::legacy::ToastStrokeConfig {
                color: slat_platform_api::legacy::BackdropColor::Semantic(
                    slat_platform_api::legacy::PresentationColor::Accent,
                ),
                width: 2.0,
            },
            ..slat_platform_api::legacy::ToastConfig::default()
        },
        ..LayoutConfig::default()
    };
    let (mut host, world, _) = host_with_state_and_config(
        config,
        TestStandIns::default().into(),
        Box::new(interaction.clone()),
        Box::new(FakeStageManager::default()),
    );
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();
    reset_toasts(&interaction);

    assert_eq!(
        host.execute(EngineCommand::Toggle),
        EngineCommandResult::Toggled {
            tiling_enabled: false
        }
    );

    let spec = interaction
        .toast_specs
        .borrow()
        .last()
        .copied()
        .expect("the toggle drew one Toast");
    assert_eq!(spec.duration_ms, 1234, "configured dwell crosses the seam");
    assert_eq!(
        spec.fade_ms,
        slat_platform_api::legacy::TOAST_FADE_DURATION_MS,
        "the built-in fade still applies"
    );
    assert_eq!(
        spec.position,
        slat_platform_api::legacy::ToastPosition::BottomRight,
        "configured position crosses the seam"
    );
    assert!(
        !spec.shadow.enabled,
        "configured shadow off crosses the seam"
    );
    assert_eq!(
        spec.stroke.width, 2.0,
        "configured stroke width crosses the seam"
    );
    assert_eq!(
        spec.stroke.color,
        slat_platform_api::legacy::BackdropColor::Semantic(
            slat_platform_api::legacy::PresentationColor::Accent
        ),
        "configured stroke colour crosses the seam"
    );
    assert_eq!(
        spec.corner_radius,
        slat_platform_api::legacy::TOAST_CORNER_RADIUS
    );
    assert_eq!(
        spec.background_alpha,
        slat_platform_api::legacy::TOAST_BACKGROUND_ALPHA
    );
}

#[test]
fn the_tiling_switch_announces_what_it_reached() {
    let (mut host, world, interaction) = recording_host();
    {
        let mut world = world.borrow_mut();
        world.displays = vec![single_display_with_spaces(7, 8)];
    }
    host.start();
    reset_toasts(&interaction);

    assert_eq!(
        host.execute(EngineCommand::Toggle),
        EngineCommandResult::Toggled {
            tiling_enabled: false
        }
    );
    assert_eq!(
        primaries(&interaction),
        vec![slat_platform_api::legacy::TOAST_TILING_OFF.to_string()],
        "the switch really went off, so the hint says so"
    );

    reset_toasts(&interaction);
    assert_eq!(
        host.execute(EngineCommand::Toggle),
        EngineCommandResult::Toggled {
            tiling_enabled: true
        }
    );
    assert_eq!(
        primaries(&interaction),
        vec![slat_platform_api::legacy::TOAST_TILING_ON.to_string()]
    );
    let shown = toasts(&interaction);
    assert_eq!(
        shown[0].0,
        DisplayId("main".into()),
        "a global scene draws on the current Space's owner display"
    );
    assert_eq!(
        shown[0].3,
        Rect::new(0.0, 0.0, 1000.0, 800.0),
        "the Toast window is anchored to that display's frame"
    );
    assert_eq!(
        shown[0].2,
        Rect::new(0.0, 25.0, 1000.0, 750.0),
        "the Toast box is placed against that display's visible frame"
    );
}

#[test]
fn the_maximize_toggle_announces_which_way_the_mode_went() {
    let (mut host, world, interaction) = recording_host();
    {
        let mut world = world.borrow_mut();
        world.displays = vec![single_display_with_spaces(7, 8)];
    }
    host.start();
    focus_window_one(&mut host, &world);
    reset_toasts(&interaction);

    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: slat_platform_api::legacy::MaximizeOutcome::Entered,
        }
    );
    assert_eq!(
        primaries(&interaction),
        vec![slat_platform_api::legacy::TOAST_MAXIMIZE_ON.to_string()],
        "the press really turned Maximize on, so the hint says so"
    );
    assert_eq!(
        toasts(&interaction)[0].0,
        DisplayId("main".into()),
        "a global scene draws on the current Space's owner display"
    );

    reset_toasts(&interaction);
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: slat_platform_api::legacy::MaximizeOutcome::Exited,
        }
    );
    assert_eq!(
        primaries(&interaction),
        vec![slat_platform_api::legacy::TOAST_MAXIMIZE_OFF.to_string()]
    );
}

#[test]
fn a_refused_maximize_toggle_sends_nothing() {
    let (mut host, world, interaction) = recording_host();
    {
        let mut world = world.borrow_mut();
        world.displays = vec![single_display_with_spaces(7, 8)];
    }
    host.start();
    // Tiling off refuses the press: `Unsupported` is a mode that never moved.
    assert_eq!(
        host.execute(EngineCommand::Toggle),
        EngineCommandResult::Toggled {
            tiling_enabled: false
        }
    );
    reset_toasts(&interaction);

    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: slat_platform_api::legacy::MaximizeOutcome::Unsupported,
        }
    );
    assert_eq!(
        toasts(&interaction)
            .into_iter()
            .map(|(_, text, _, _)| text)
            .collect::<Vec<_>>(),
        vec![slat_platform_api::legacy::ToastText::warning(
            "Window cannot be maximized"
        )],
        "a refused maximize press announces why it could not execute"
    );
}

#[test]
fn a_disabled_toast_switch_sends_no_scene() {
    let (mut host, world, interaction) = recording_host();
    {
        let mut world = world.borrow_mut();
        world.displays = vec![single_display_with_spaces(7, 8)];
    }
    host.spaces.update_layout_config(|config| {
        config.toast.enabled = false;
    });
    host.start();
    reset_toasts(&interaction);

    // Monocle is a scene of its own (spec scene 2) and honours the same
    // switch: the press comes first, while tiling is still on and the mode
    // really enters.
    focus_window_one(&mut host, &world);
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: slat_platform_api::legacy::MaximizeOutcome::Entered,
        }
    );
    assert_eq!(
        host.execute(EngineCommand::Toggle),
        EngineCommandResult::Toggled {
            tiling_enabled: false
        }
    );
    focus_window_one(&mut host, &world);
    host.execute(EngineCommand::ToggleFloating);
    host.execute(EngineCommand::AdjustLayoutRatio(
        slat_platform_api::legacy::LayoutRatioAction::Cycle,
    ));
    host.on_stage_manager_observation(StageManagerObservation::Enabled(true));
    assert!(
        toasts(&interaction).is_empty(),
        "`toast.enabled = false` silences every scene: {:?}",
        toasts(&interaction)
    );
    // The state changes themselves still happen.
    assert!(!host.tiling_enabled());
    assert_eq!(host.pause_reason(), Some(PauseReason::StageManager));
}

#[test]
fn the_window_layer_toggle_announces_the_layer_it_reached() {
    let (mut host, world, interaction) = recording_host();
    {
        let mut world = world.borrow_mut();
        world.displays = vec![single_display_with_spaces(7, 8)];
    }
    host.start();
    focus_window_one(&mut host, &world);
    host.note_focus_event(Some(WindowId(1)));
    reset_toasts(&interaction);

    assert_eq!(
        host.execute(EngineCommand::ToggleFloating),
        EngineCommandResult::ToggledFloating {
            layer: Some(WindowClass::Floating)
        }
    );
    assert_eq!(
        primaries(&interaction),
        vec![slat_platform_api::legacy::TOAST_FLOATING.to_string()],
        "the window really moved to the Floating layer"
    );

    reset_toasts(&interaction);
    assert_eq!(
        host.execute(EngineCommand::ToggleFloating),
        EngineCommandResult::ToggledFloating {
            layer: Some(WindowClass::Tiled)
        }
    );
    assert_eq!(
        primaries(&interaction),
        vec![slat_platform_api::legacy::TOAST_TILING.to_string()]
    );
}

#[test]
fn a_rejected_window_layer_toggle_sends_nothing() {
    let (mut host, world, interaction) = recording_host();
    {
        let mut world = world.borrow_mut();
        world.displays = vec![single_display_with_spaces(7, 8)];
        // The system reports no focused window, so the command is refused.
        world.focused_now = None;
    }
    host.start();
    reset_toasts(&interaction);

    assert!(matches!(
        host.execute(EngineCommand::ToggleFloating),
        EngineCommandResult::ToggledFloating { layer: None }
    ));
    assert_eq!(
        toasts(&interaction)
            .into_iter()
            .map(|(_, text, _, _)| text)
            .collect::<Vec<_>>(),
        vec![slat_platform_api::legacy::ToastText::warning(
            "Cannot toggle window layer"
        )],
        "a refused layer toggle announces why it could not execute"
    );
}

#[test]
fn a_ratio_cycle_announces_the_share_it_just_stored() {
    let (mut host, world, interaction) = recording_host();
    {
        let mut world = world.borrow_mut();
        world.displays = vec![single_display_with_spaces(7, 8)];
    }
    host.start();
    focus_window_one(&mut host, &world);
    reset_toasts(&interaction);

    assert_eq!(
        host.execute(EngineCommand::SetSlotProfileRatio {
            slot: 0,
            ratio: 0.2,
        }),
        EngineCommandResult::SlotProfileEdited {
            outcome: slat_platform_api::legacy::SlotProfileEditOutcome::Applied
        }
    );
    reset_toasts(&interaction);
    assert_eq!(
        host.execute(EngineCommand::AdjustLayoutRatio(
            slat_platform_api::legacy::LayoutRatioAction::Cycle
        )),
        EngineCommandResult::SlotProfileEdited {
            outcome: slat_platform_api::legacy::SlotProfileEditOutcome::Applied
        }
    );
    assert_eq!(
        primaries(&interaction),
        vec!["0.333".to_string()],
        "0.2 cycles to the next preset, 1/3, formatted without a tail"
    );
}

#[test]
fn a_refused_ratio_cycle_sends_nothing() {
    let (mut host, world, interaction) = recording_host();
    {
        let mut world = world.borrow_mut();
        world.displays = vec![single_display_with_spaces(7, 8)];
        world.focused_now = None;
    }
    host.start();
    reset_toasts(&interaction);

    let result = host.execute(EngineCommand::AdjustLayoutRatio(
        slat_platform_api::legacy::LayoutRatioAction::Cycle,
    ));
    assert!(matches!(
        result,
        EngineCommandResult::SlotProfileEdited {
            outcome: slat_platform_api::legacy::SlotProfileEditOutcome::NoFocusedTilingWindow
        }
    ));
    assert_eq!(
        toasts(&interaction)
            .into_iter()
            .map(|(_, text, _, _)| text)
            .collect::<Vec<_>>(),
        vec![slat_platform_api::legacy::ToastText::warning(
            "Only tiled windows can resize ratio"
        )],
        "a refused ratio cycle announces why it could not execute"
    );
}

#[test]
fn a_stage_manager_pause_sends_its_reason_and_resume_stays_silent() {
    let (mut host, world, interaction) = recording_host();
    {
        let mut world = world.borrow_mut();
        world.displays = vec![single_display_with_spaces(7, 8)];
    }
    host.start();
    reset_toasts(&interaction);

    host.on_stage_manager_observation(StageManagerObservation::Enabled(true));
    let shown = toasts(&interaction);
    assert_eq!(shown.len(), 1, "one pause hint: {shown:?}");
    assert_eq!(
        shown[0].1.primary,
        slat_platform_api::legacy::TOAST_TILING_PAUSED
    );
    assert_eq!(
        shown[0].1.secondary.as_deref(),
        Some(slat_platform_api::legacy::TOAST_REASON_STAGE_MANAGER),
        "the reason line says where the pause came from"
    );

    // The same fact again is not a transition and must not redraw.
    reset_toasts(&interaction);
    host.on_stage_manager_observation(StageManagerObservation::Enabled(true));
    assert!(
        toasts(&interaction).is_empty(),
        "an unchanged pause is not a state change"
    );

    // Resuming has no copy in the spec: it draws nothing.
    reset_toasts(&interaction);
    host.on_stage_manager_observation(StageManagerObservation::Enabled(false));
    assert!(toasts(&interaction).is_empty(), "resume stays silent");
}

#[test]
fn a_display_focus_names_the_display_it_landed_on() {
    let (mut host, world, interaction) = recording_host();
    {
        let mut world = world.borrow_mut();
        world.displays = side_by_side_displays(SpaceId(7), SpaceId(8));
        world.spaces = HashMap::from([
            (WindowId(1), vec![SpaceId(7)]),
            (WindowId(2), vec![SpaceId(7)]),
        ]);
    }
    host.start();
    focus_window_one(&mut host, &world);
    reset_toasts(&interaction);

    assert_eq!(
        host.focus_display_target(slat_platform_api::legacy::DisplayTarget::Direction(
            FocusDirection::Right
        )),
        slat_platform_api::legacy::DisplayFocusOutcome::Focused
    );
    let shown = toasts(&interaction);
    assert_eq!(shown.len(), 1, "one display hint: {shown:?}");
    assert_eq!(
        shown[0].1,
        slat_platform_api::legacy::ToastText::new("Right"),
        "the hint is the target display's system name"
    );
    assert_eq!(
        shown[0].0,
        DisplayId("right".into()),
        "the hint draws on the target display's Toast window"
    );
    assert_eq!(
        shown[0].3,
        Rect::new(1000.0, 0.0, 1200.0, 900.0),
        "and is anchored to that display's frame"
    );
    assert_eq!(
        shown[0].2,
        Rect::new(1000.0, 25.0, 1200.0, 850.0),
        "and against the target display's visible frame"
    );
}

#[test]
fn a_single_display_focus_sends_no_display_hint() {
    let (mut host, world, interaction) = recording_host();
    {
        let mut world = world.borrow_mut();
        world.displays = vec![single_display_with_spaces(7, 8)];
    }
    host.start();
    reset_toasts(&interaction);

    // The only display is already the focus display: the command that names
    // it is a no-op, so nothing landed and nothing is announced.
    assert_eq!(
        host.focus_display_target(slat_platform_api::legacy::DisplayTarget::Id(DisplayId(
            "main".into()
        ))),
        slat_platform_api::legacy::DisplayFocusOutcome::Noop
    );
    assert!(
        toasts(&interaction).is_empty(),
        "a single-display desktop is never told its own name"
    );
}

#[test]
fn a_cross_display_container_move_names_the_target_display() {
    let (mut host, world, interaction) = recording_host();
    {
        let mut world = world.borrow_mut();
        world.displays = side_by_side_displays(SpaceId(7), SpaceId(8));
        world.spaces = HashMap::from([
            (WindowId(1), vec![SpaceId(7)]),
            (WindowId(2), vec![SpaceId(7)]),
        ]);
    }
    host.start();
    host.spaces.ensure_space(SpaceId(8));
    focus_window_one(&mut host, &world);
    reset_toasts(&interaction);

    assert_eq!(
        host.move_focused_container_to_display(
            slat_platform_api::legacy::DisplayTarget::Direction(FocusDirection::Right),
            true,
        ),
        slat_platform_api::legacy::ContainerMoveOutcome::Moved
    );
    let shown = toasts(&interaction);
    assert_eq!(shown.len(), 1, "one display hint: {shown:?}");
    assert_eq!(
        shown[0].1,
        slat_platform_api::legacy::ToastText::new("Right")
    );
    assert_eq!(shown[0].0, DisplayId("right".into()));
}

#[test]
fn a_same_display_space_move_sends_no_display_hint() {
    let (mut host, world, interaction) = recording_host();
    {
        let mut world = world.borrow_mut();
        world.displays = vec![single_display_with_spaces(7, 8)];
    }
    host.start();
    host.spaces.ensure_space(SpaceId(8));
    focus_window_one(&mut host, &world);
    reset_toasts(&interaction);

    assert_eq!(
        host.move_focused_container_to_space(
            slat_platform_api::legacy::SpaceTarget::Id(SpaceId(8)),
            false,
        ),
        slat_platform_api::legacy::ContainerMoveOutcome::Moved
    );
    assert!(
        toasts(&interaction).is_empty(),
        "moving within one display's strip names no display"
    );
}

#[test]
fn a_failed_display_focus_sends_no_hint() {
    let (mut host, world, interaction) = recording_host();
    {
        let mut world = world.borrow_mut();
        world.displays = side_by_side_displays(SpaceId(7), SpaceId(8));
        // The target display reports no current Space: the command refuses
        // rather than guessing a Space, and a refusal owes no hint.
        world.displays[1].current_space = None;
    }
    host.start();
    focus_window_one(&mut host, &world);
    reset_toasts(&interaction);

    assert_eq!(
        host.focus_display_target(slat_platform_api::legacy::DisplayTarget::Direction(
            FocusDirection::Right
        )),
        slat_platform_api::legacy::DisplayFocusOutcome::Failed
    );
    assert_eq!(
        toasts(&interaction)
            .into_iter()
            .map(|(_, text, _, _)| text)
            .collect::<Vec<_>>(),
        vec![slat_platform_api::legacy::ToastText::warning(
            "Could not focus display"
        )],
        "a failed display focus announces why it did not execute"
    );
}

#[test]
fn a_failed_cross_display_container_move_sends_no_hint() {
    let (mut host, world, interaction) = recording_host();
    {
        let mut world = world.borrow_mut();
        world.displays = side_by_side_displays(SpaceId(7), SpaceId(8));
        world.displays[1].current_space = None;
        world.spaces = HashMap::from([
            (WindowId(1), vec![SpaceId(7)]),
            (WindowId(2), vec![SpaceId(7)]),
        ]);
    }
    host.start();
    focus_window_one(&mut host, &world);
    reset_toasts(&interaction);

    assert_eq!(
        host.move_focused_container_to_display(
            slat_platform_api::legacy::DisplayTarget::Direction(FocusDirection::Right),
            true,
        ),
        slat_platform_api::legacy::ContainerMoveOutcome::Failed
    );
    assert_eq!(
        toasts(&interaction)
            .into_iter()
            .map(|(_, text, _, _)| text)
            .collect::<Vec<_>>(),
        vec![slat_platform_api::legacy::ToastText::warning(
            "Could not move window"
        )],
        "a failed cross-display move announces why it did not execute"
    );
}

#[test]
fn moving_a_window_to_a_fullscreen_space_warns_the_user() {
    let (mut host, world, interaction) = recording_host();
    {
        let mut world = world.borrow_mut();
        let mut display = single_display_with_spaces(7, 8);
        if let Some(spaces) = display.spaces.as_mut() {
            spaces[1].kind = slat_platform_api::legacy::SpaceType::FullscreenApp;
        }
        world.displays = vec![display];
    }
    host.start();
    focus_window_one(&mut host, &world);
    reset_toasts(&interaction);

    assert_eq!(
        host.move_focused_container_to_space(
            slat_platform_api::legacy::SpaceTarget::Step(
                slat_platform_api::legacy::SpaceStep::Next
            ),
            true,
        ),
        slat_platform_api::legacy::ContainerMoveOutcome::TargetSpaceFullscreen
    );
    assert_eq!(
        toasts(&interaction)
            .into_iter()
            .map(|(_, text, _, _)| text)
            .collect::<Vec<_>>(),
        vec![slat_platform_api::legacy::ToastText::warning(
            "Cannot move to fullscreen Space"
        )]
    );
}

#[test]
fn focus_and_swap_with_no_neighbour_warn_the_user() {
    let (mut host, world, interaction) = recording_host();
    {
        let mut world = world.borrow_mut();
        world.displays = vec![single_display_with_spaces(7, 8)];
    }
    host.start();
    focus_window_one(&mut host, &world);
    reset_toasts(&interaction);

    assert!(matches!(
        host.execute(EngineCommand::Focus {
            command: slat_platform_api::legacy::FocusCommand::Left,
            floating_entry: None,
        }),
        EngineCommandResult::Focused { changed: false, .. }
    ));
    assert_eq!(
        toasts(&interaction)
            .into_iter()
            .map(|(_, text, _, _)| text)
            .collect::<Vec<_>>(),
        vec![slat_platform_api::legacy::ToastText::warning(
            "No window in that direction"
        )]
    );

    reset_toasts(&interaction);
    assert_eq!(
        host.execute(EngineCommand::Swap(FocusDirection::Left)),
        EngineCommandResult::Swapped {
            outcome: ContainerSwapOutcome::Rejected(ContainerSwapRejection::NoNeighbour),
        }
    );
    assert_eq!(
        toasts(&interaction)
            .into_iter()
            .map(|(_, text, _, _)| text)
            .collect::<Vec<_>>(),
        vec![slat_platform_api::legacy::ToastText::warning(
            "No window to swap in that direction"
        )]
    );
}

#[test]
fn out_of_range_space_switch_warns_with_detail() {
    let (mut host, world, interaction) = recording_host();
    {
        let mut world = world.borrow_mut();
        world.displays = vec![single_display_with_spaces(7, 8)];
    }
    host.start();
    reset_toasts(&interaction);

    assert_eq!(
        host.switch_space_target(slat_platform_api::legacy::SpaceTarget::Index(9)),
        slat_platform_api::legacy::SpaceSwitchCommandOutcome::Failed
    );
    assert_eq!(
        toasts(&interaction)
            .into_iter()
            .map(|(_, text, _, _)| text)
            .collect::<Vec<_>>(),
        vec![
            slat_platform_api::legacy::ToastText::warning("Target Space not found")
                .with_detail("Space 9")
        ]
    );
}

#[test]
fn protected_quit_app_and_fullscreen_without_focus_warn_the_user() {
    let (mut host, world, interaction) = recording_host();
    {
        let mut world = world.borrow_mut();
        world.displays = vec![single_display_with_spaces(7, 8)];
        world.focused_now = None;
        world.frontmost_application = Some(slat_platform_api::legacy::FrontmostApplication {
            pid: 999,
            bundle_identifier: Some("com.apple.finder".into()),
            executable_name: Some("Finder".into()),
        });
    }
    host.start();
    reset_toasts(&interaction);

    assert_eq!(
        host.execute(EngineCommand::QuitApp),
        EngineCommandResult::QuitApp {
            outcome: slat_platform_api::legacy::QuitAppOutcome::Protected,
        }
    );
    assert_eq!(
        host.execute(EngineCommand::ToggleFullscreen),
        EngineCommandResult::Fullscreen {
            outcome: slat_platform_api::legacy::FullscreenOutcome::NoFocusedWindow,
        }
    );
    assert_eq!(
        toasts(&interaction)
            .into_iter()
            .map(|(_, text, _, _)| text)
            .collect::<Vec<_>>(),
        vec![
            slat_platform_api::legacy::ToastText::warning("Protected app cannot be quit"),
            slat_platform_api::legacy::ToastText::warning("No focused window"),
        ]
    );
}
