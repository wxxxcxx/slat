//! Close-window and quit-application outcomes, protection rules, reveal-first,
//! tiling-off/pause independence and hotkey consumption.

use super::*;
use slat_platform_api::legacy::{CloseWindowOutcome, FrontmostApplication, QuitAppOutcome};

fn close_result(outcome: CloseWindowOutcome) -> EngineCommandResult {
    EngineCommandResult::CloseWindow { outcome }
}

fn quit_result(outcome: QuitAppOutcome) -> EngineCommandResult {
    EngineCommandResult::QuitApp { outcome }
}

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

fn frontmost(pid: i32, bundle: Option<&str>) -> Option<FrontmostApplication> {
    Some(FrontmostApplication {
        pid,
        bundle_identifier: bundle.map(str::to_string),
        executable_name: None,
    })
}

#[test]
fn close_window_outcomes_follow_live_focus_and_write_result() {
    let (mut host, world, _) = host_with_state();
    assert_eq!(
        host.execute(EngineCommand::CloseWindow),
        close_result(CloseWindowOutcome::NoFocusedWindow)
    );
    assert!(world.borrow().closed.is_empty());

    let (mut host, world, _) = focused_host();
    assert_eq!(
        host.execute(EngineCommand::CloseWindow),
        close_result(CloseWindowOutcome::Closed)
    );
    assert_eq!(world.borrow().closed, vec![WindowId(1)]);

    let (mut host, world, _) = focused_host();
    world.borrow_mut().reject_writes_for = Some(WindowId(1));
    assert_eq!(
        host.execute(EngineCommand::CloseWindow),
        close_result(CloseWindowOutcome::Unsupported)
    );
    assert!(world.borrow().closed.is_empty());

    let (mut host, world, _) = focused_host();
    world.borrow_mut().fail_focused_now = true;
    assert_eq!(
        host.execute(EngineCommand::CloseWindow),
        close_result(CloseWindowOutcome::NoFocusedWindow)
    );

    let (mut host, world, _) = focused_host();
    host.desktop_io_enabled = false;
    assert_eq!(
        host.execute(EngineCommand::CloseWindow),
        close_result(CloseWindowOutcome::Unsupported)
    );
    assert!(world.borrow().closed.is_empty());
}

#[test]
fn close_window_closes_an_unmanaged_live_focused_window() {
    let (mut host, world, _) = host_with_state();
    host.start();
    world.borrow_mut().windows.push(live_window(WindowId(99)));
    system_focused(&world, Some(WindowId(99)));
    assert_eq!(
        host.execute(EngineCommand::CloseWindow),
        close_result(CloseWindowOutcome::Closed)
    );
    assert_eq!(world.borrow().closed, vec![WindowId(99)]);
}

#[test]
fn a_parked_standin_window_is_revealed_and_activated_before_close() {
    let standins = RecordingEngineStandIns::default();
    let (mut host, world, _) =
        host_with_standin_space_probe(proxied_window_world(SpaceId(7)), standins);
    host.start();
    system_focused(&world, Some(WindowId(1)));
    world.borrow().events.borrow_mut().clear();

    assert_eq!(
        host.execute(EngineCommand::CloseWindow),
        close_result(CloseWindowOutcome::Closed)
    );
    let events = world.borrow().events.borrow().clone();
    let position = |needle: &str| {
        events
            .iter()
            .position(|event| event == needle)
            .unwrap_or_else(|| panic!("missing {needle}: {events:?}"))
    };
    assert!(position("unpark:1") < position("activate:1"));
    assert!(position("activate:1") < position("close:1"));
}

#[test]
fn quit_app_outcomes_cover_terminate_missing_and_refused() {
    let (mut host, _world, _) = host_with_state();
    assert_eq!(
        host.execute(EngineCommand::QuitApp),
        quit_result(QuitAppOutcome::NoFrontmostApp)
    );

    let (mut host, world, _) = host_with_state();
    world.borrow_mut().frontmost_application = frontmost(4242, Some("com.example.Editor"));
    assert_eq!(
        host.execute(EngineCommand::QuitApp),
        quit_result(QuitAppOutcome::Terminated)
    );
    assert_eq!(world.borrow().terminated_pids, vec![4242]);

    let (mut host, world, _) = host_with_state();
    world.borrow_mut().frontmost_application = frontmost(4242, None);
    assert_eq!(
        host.execute(EngineCommand::QuitApp),
        quit_result(QuitAppOutcome::Terminated),
        "a windowless app with no bundle id is still a quit target"
    );

    let (mut host, world, _) = host_with_state();
    world.borrow_mut().frontmost_application = frontmost(4242, Some("com.example.Editor"));
    world.borrow_mut().reject_terminate = true;
    assert_eq!(
        host.execute(EngineCommand::QuitApp),
        quit_result(QuitAppOutcome::Unsupported)
    );
    assert!(world.borrow().terminated_pids.is_empty());

    let (mut host, world, _) = host_with_state();
    world.borrow_mut().fail_frontmost_application = true;
    assert_eq!(
        host.execute(EngineCommand::QuitApp),
        quit_result(QuitAppOutcome::NoFrontmostApp)
    );

    let (mut host, world, _) = host_with_state();
    world.borrow_mut().frontmost_application = frontmost(4242, Some("com.example.Editor"));
    host.desktop_io_enabled = false;
    assert_eq!(
        host.execute(EngineCommand::QuitApp),
        quit_result(QuitAppOutcome::Unsupported)
    );
}

#[test]
fn quit_app_protects_finder_daemon_and_slat_app() {
    let (mut host, world, _) = host_with_state();
    for (pid, bundle) in [
        (10, Some("com.apple.finder")),
        (11, Some("com.apple.Finder")),
        (12, Some("com.example.SlatApp")),
        (13, Some("dev.slat.app")),
        (std::process::id() as i32, Some("com.example.Editor")),
    ] {
        world.borrow_mut().frontmost_application = frontmost(pid, bundle);
        assert_eq!(
            host.execute(EngineCommand::QuitApp),
            quit_result(QuitAppOutcome::Protected),
            "pid {pid} bundle {bundle:?}"
        );
    }
    assert!(world.borrow().terminated_pids.is_empty());
    world.borrow_mut().frontmost_application = Some(FrontmostApplication {
        pid: 14,
        bundle_identifier: None,
        executable_name: Some("SlatApp".into()),
    });
    assert_eq!(
        host.execute(EngineCommand::QuitApp),
        quit_result(QuitAppOutcome::Protected),
        "a bare SlatApp executable has no bundle id and is still protected"
    );
    assert!(world.borrow().terminated_pids.is_empty());
}

#[test]
fn window_actions_run_with_tiling_off_and_stage_manager_pause() {
    let (mut host, _world, _) = focused_host();
    let _ = host.execute(EngineCommand::Toggle);
    assert_eq!(
        host.execute(EngineCommand::CloseWindow),
        close_result(CloseWindowOutcome::Closed),
        "tiling off does not block closeWindow"
    );

    let (mut host, world, _) = focused_host();
    host.on_stage_manager_observation(slat_platform_api::legacy::StageManagerObservation::Enabled(
        true,
    ));
    assert!(!host.facts.effective_tiling_enabled());
    world.borrow_mut().frontmost_application = frontmost(4242, Some("com.example.Editor"));
    assert_eq!(
        host.execute(EngineCommand::CloseWindow),
        close_result(CloseWindowOutcome::Closed),
        "Stage Manager pause does not block closeWindow"
    );
    assert_eq!(
        host.execute(EngineCommand::QuitApp),
        quit_result(QuitAppOutcome::Terminated),
        "Stage Manager pause does not block quitApp"
    );
}

#[test]
fn close_and_quit_hotkeys_consume_only_with_a_live_target() {
    let (mut host, world, _) = host_with_state();
    assert!(!host.hotkey_should_consume(slat_platform_api::legacy::HotkeyAction::CloseWindow));
    assert!(!host.hotkey_should_consume(slat_platform_api::legacy::HotkeyAction::QuitApp));

    host.start();
    system_focused(&world, Some(WindowId(1)));
    assert!(host.hotkey_should_consume(slat_platform_api::legacy::HotkeyAction::CloseWindow));
    assert!(!host.hotkey_should_consume(slat_platform_api::legacy::HotkeyAction::QuitApp));

    world.borrow_mut().frontmost_application = frontmost(4242, Some("com.example.Editor"));
    assert!(host.hotkey_should_consume(slat_platform_api::legacy::HotkeyAction::QuitApp));

    world.borrow_mut().frontmost_application = frontmost(1, Some("com.apple.finder"));
    assert!(
        host.hotkey_should_consume(slat_platform_api::legacy::HotkeyAction::QuitApp),
        "a frontmost protected app still consumes the chord"
    );
}
