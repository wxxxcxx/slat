//! Native fullscreen command primitives: outcomes, fallback, reveal-first,
//! tiling-off/pause independence and Monocle preservation.

use super::super::*;
use crate::test_support_ids::legacy_surface_to_logical;
use slat_platform_api::legacy::FullscreenOutcome;

fn focused_host() -> (
    EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    Rc<RefCell<TestWorld>>,
    TestDiagnostics,
) {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    system_focused(&world, Some(WindowId(1)));
    (host, world, diagnostics)
}

fn fullscreen_result(outcome: FullscreenOutcome) -> EngineCommandResult {
    EngineCommandResult::Fullscreen { outcome }
}

#[test]
fn fullscreen_outcomes_follow_idempotence_and_live_focus() {
    let (mut host, world, _) = host_with_state();
    assert_eq!(
        host.execute(EngineCommand::EnterFullscreen),
        fullscreen_result(FullscreenOutcome::NoFocusedWindow)
    );
    assert_eq!(
        host.execute(EngineCommand::ExitFullscreen),
        fullscreen_result(FullscreenOutcome::NoFocusedWindow)
    );
    assert_eq!(
        host.execute(EngineCommand::ToggleFullscreen),
        fullscreen_result(FullscreenOutcome::NoFocusedWindow)
    );

    host.start();
    system_focused(&world, Some(WindowId(1)));
    assert_eq!(
        host.execute(EngineCommand::ExitFullscreen),
        fullscreen_result(FullscreenOutcome::NotFullscreen),
        "a non-fullscreen window is a zero-write no-op"
    );
    assert!(world.borrow().fullscreen_exits.is_empty());

    assert_eq!(
        host.execute(EngineCommand::EnterFullscreen),
        fullscreen_result(FullscreenOutcome::Entered)
    );
    assert_eq!(world.borrow().fullscreen_attempts, vec![WindowId(1)]);
    assert_eq!(
        host.execute(EngineCommand::EnterFullscreen),
        fullscreen_result(FullscreenOutcome::AlreadyFullscreen)
    );
    assert_eq!(
        world.borrow().fullscreen_attempts,
        vec![WindowId(1)],
        "already-fullscreen never writes again"
    );

    assert_eq!(
        host.execute(EngineCommand::ToggleFullscreen),
        fullscreen_result(FullscreenOutcome::Exited),
        "toggle delegates exit when the live window is fullscreen"
    );
    assert_eq!(world.borrow().fullscreen_exits, vec![WindowId(1)]);
}

#[test]
fn fullscreen_reaches_a_focused_window_outside_the_tiling_tree() {
    let (mut host, world, _) = host_with_state();
    host.start();
    world.borrow_mut().windows.push(live_window(WindowId(99)));
    system_focused(&world, Some(WindowId(99)));

    assert_eq!(
        host.execute(EngineCommand::ToggleFullscreen),
        fullscreen_result(FullscreenOutcome::Entered),
        "a focus outside every Known Space is still a fullscreen target"
    );
    assert_eq!(world.borrow().fullscreen_attempts, vec![WindowId(99)]);
}

#[test]
fn desktop_io_off_is_unsupported_without_a_write() {
    let (mut host, world, _) = focused_host();
    host.desktop_io_enabled = false;
    assert_eq!(
        host.execute(EngineCommand::EnterFullscreen),
        fullscreen_result(FullscreenOutcome::Unsupported)
    );
    assert!(world.borrow().fullscreen_attempts.is_empty());
    assert!(world.borrow().fullscreen_exits.is_empty());
}

#[test]
fn refused_attribute_write_falls_back_to_the_fullscreen_button() {
    let (mut host, world, _) = focused_host();
    world.borrow_mut().reject_writes_for = Some(WindowId(1));
    assert_eq!(
        host.execute(EngineCommand::EnterFullscreen),
        fullscreen_result(FullscreenOutcome::Entered)
    );
    let events = world.borrow().events.borrow().clone();
    assert!(events.iter().any(|event| event == "fullscreen:1"));
    assert!(events.iter().any(|event| event == "press-fullscreen:1"));

    let (mut host, world, _) = focused_host();
    world.borrow_mut().windows[0].is_full_screen = true;
    world.borrow_mut().reject_writes_for = Some(WindowId(1));
    assert_eq!(
        host.execute(EngineCommand::ExitFullscreen),
        fullscreen_result(FullscreenOutcome::Exited)
    );
    let events = world.borrow().events.borrow().clone();
    assert!(events.iter().any(|event| event == "exit-fullscreen:1"));
    assert!(events.iter().any(|event| event == "press-fullscreen:1"));
}

#[test]
fn both_write_and_press_failing_is_unsupported() {
    let (mut host, world, _) = focused_host();
    world.borrow_mut().reject_writes_for = Some(WindowId(1));
    world.borrow_mut().reject_presses_for = Some(WindowId(1));
    assert_eq!(
        host.execute(EngineCommand::EnterFullscreen),
        fullscreen_result(FullscreenOutcome::Unsupported)
    );

    let (mut host, world, _) = focused_host();
    world.borrow_mut().windows[0].is_full_screen = true;
    world.borrow_mut().reject_writes_for = Some(WindowId(1));
    world.borrow_mut().reject_presses_for = Some(WindowId(1));
    assert_eq!(
        host.execute(EngineCommand::ExitFullscreen),
        fullscreen_result(FullscreenOutcome::Unsupported)
    );
}

#[test]
fn a_state_already_matching_the_target_never_presses_the_button() {
    let (mut host, world, _) = focused_host();
    world.borrow_mut().reject_writes_for = Some(WindowId(1));
    world.borrow_mut().fullscreen_on_failed_write = Some(true);
    assert_eq!(
        host.execute(EngineCommand::EnterFullscreen),
        fullscreen_result(FullscreenOutcome::Entered)
    );
    let events = world.borrow().events.borrow().clone();
    assert!(
        !events.iter().any(|event| event == "press-fullscreen:1"),
        "a failed write whose state already reads entered must not press: {events:?}"
    );

    let (mut host, world, _) = focused_host();
    world.borrow_mut().windows[0].is_full_screen = true;
    world.borrow_mut().reject_writes_for = Some(WindowId(1));
    world.borrow_mut().fullscreen_on_failed_write = Some(false);
    assert_eq!(
        host.execute(EngineCommand::ExitFullscreen),
        fullscreen_result(FullscreenOutcome::Exited)
    );
    let events = world.borrow().events.borrow().clone();
    assert!(
        !events.iter().any(|event| event == "press-fullscreen:1"),
        "a failed exit whose state already reads not-fullscreen must not press: {events:?}"
    );
}

#[test]
fn a_parked_standin_window_is_revealed_and_activated_before_fullscreen() {
    let standins = RecordingEngineStandIns::default();
    let (mut host, world, _) =
        host_with_standin_space_probe(proxied_window_world(SpaceId(7)), standins);
    host.start();
    system_focused(&world, Some(WindowId(1)));
    world.borrow().events.borrow_mut().clear();

    assert_eq!(
        host.execute(EngineCommand::EnterFullscreen),
        fullscreen_result(FullscreenOutcome::Entered)
    );
    let events = world.borrow().events.borrow().clone();
    let position = |needle: &str| {
        events
            .iter()
            .position(|event| event == needle)
            .unwrap_or_else(|| panic!("missing {needle}: {events:?}"))
    };
    assert!(position("unpark:1") < position("activate:1"));
    assert!(position("activate:1") < position("fullscreen:1"));
}

#[test]
fn fullscreen_runs_with_tiling_off_and_stage_manager_pause() {
    let (mut host, _world, _) = focused_host();
    assert_eq!(
        host.execute(EngineCommand::Toggle),
        EngineCommandResult::Toggled {
            tiling_enabled: false
        }
    );
    assert_eq!(
        host.execute(EngineCommand::EnterFullscreen),
        fullscreen_result(FullscreenOutcome::Entered),
        "tiling off does not block native fullscreen"
    );

    let (mut host, world, _) = focused_host();
    host.on_stage_manager_observation(slat_platform_api::legacy::StageManagerObservation::Enabled(
        true,
    ));
    assert!(!host.facts.effective_tiling_enabled());
    world.borrow_mut().windows[1].is_full_screen = false;
    system_focused(&world, Some(WindowId(2)));
    assert_eq!(
        host.execute(EngineCommand::EnterFullscreen),
        fullscreen_result(FullscreenOutcome::Entered),
        "Stage Manager pause does not block native fullscreen"
    );
}

#[test]
fn fullscreen_keeps_maximize_and_exits_windows_outside_the_tree() {
    let (mut host, world, _) = focused_host();
    let space = host.spaces.current_space().expect("a current Space");
    world.borrow_mut().focused_window = Some(WindowId(1));
    world.borrow_mut().focused_now = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    host.note_focus_event(Some(WindowId(1)));
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: slat_platform_api::legacy::MaximizeOutcome::Entered,
        }
    );
    assert_eq!(
        host.execute(EngineCommand::EnterFullscreen),
        fullscreen_result(FullscreenOutcome::Entered)
    );
    assert!(
        host.spaces.maximize_for_space(space).is_some(),
        "native fullscreen never clears the Space's Maximize"
    );

    let (mut host, world, _) = host_with_state();
    world.borrow_mut().windows[0].is_full_screen = true;
    system_focused(&world, Some(WindowId(1)));
    assert!(
        host.spaces
            .window_space(legacy_surface_to_logical(WindowId(1)))
            .is_none(),
        "the fullscreen window is outside every tiling tree"
    );
    assert_eq!(
        host.execute(EngineCommand::ExitFullscreen),
        fullscreen_result(FullscreenOutcome::Exited)
    );
    assert_eq!(world.borrow().fullscreen_exits, vec![WindowId(1)]);
}

#[test]
fn a_stale_live_fact_resolves_fullscreen_state_from_control_state() {
    let (mut host, world, _) = focused_host();
    world
        .borrow_mut()
        .control_state_fullscreen
        .insert(WindowId(1), true);
    assert_eq!(
        host.execute(EngineCommand::EnterFullscreen),
        fullscreen_result(FullscreenOutcome::AlreadyFullscreen),
        "the direct control-state read turns a stale live false into idempotence"
    );
    assert!(world.borrow().fullscreen_attempts.is_empty());
    assert_eq!(
        host.execute(EngineCommand::ToggleFullscreen),
        fullscreen_result(FullscreenOutcome::Exited),
        "toggle consults the same live fullscreen fact"
    );
    assert_eq!(world.borrow().fullscreen_exits, vec![WindowId(1)]);
}

#[test]
fn fullscreen_hotkeys_are_consumed_for_any_live_focus() {
    use slat_platform_api::legacy::HotkeyAction;
    let actions = [
        HotkeyAction::EnterFullscreen,
        HotkeyAction::ExitFullscreen,
        HotkeyAction::ToggleFullscreen,
    ];
    let (mut host, world, _) = host_with_state();
    host.start();
    system_focused(&world, Some(WindowId(1)));
    for action in actions {
        assert!(host.hotkey_should_consume(action), "{action:?}");
    }

    world.borrow_mut().windows.push(live_window(WindowId(99)));
    system_focused(&world, Some(WindowId(99)));
    for action in actions {
        assert!(
            host.hotkey_should_consume(action),
            "unmanaged window still consumes {action:?}"
        );
    }

    let (mut host, world, _) = focused_host();
    assert_eq!(
        host.execute(EngineCommand::Toggle),
        EngineCommandResult::Toggled {
            tiling_enabled: false
        }
    );
    system_focused(&world, Some(WindowId(1)));
    for action in actions {
        assert!(
            host.hotkey_should_consume(action),
            "tiling off still consumes {action:?}"
        );
    }

    let (mut host, world, _) = focused_host();
    host.on_stage_manager_observation(slat_platform_api::legacy::StageManagerObservation::Enabled(
        true,
    ));
    system_focused(&world, Some(WindowId(1)));
    for action in actions {
        assert!(
            host.hotkey_should_consume(action),
            "Stage Manager pause still consumes {action:?}"
        );
    }

    system_focused(&world, None);
    for action in actions {
        assert!(
            !host.hotkey_should_consume(action),
            "no live focus passes {action:?} through"
        );
    }
}
