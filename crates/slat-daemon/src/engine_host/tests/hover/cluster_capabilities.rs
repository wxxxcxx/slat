//! Revealing the Stand-In cluster and its controls from hover and click.

use super::super::*;
use slat_platform_api::legacy::LogicalWindowId;

/// The engine only ever holds `Box<dyn EngineStandIns>`, and production puts
/// `ManagedStandIns` there. A recording `EngineStandIns` bypasses that wrapper,
/// so hover can look correct in tests while the platform never hears about it.
/// This test drives the real wrapper and asserts the platform-side presenter
/// records the fade and the hover/pressed presentation.
#[test]
fn hover_reaches_the_platform_presenter_through_the_production_standin_wrapper() {
    let platform = RecordingPlatformPresenter::default();
    let visibility = platform.visibility.clone();
    let presentations = platform.presentations.clone();
    let mut managed = StandInHost::new(
        StandInHostPorts {
            presenter: Box::new(platform),
            snapshots: Box::new(NoopSnapshotRuntime),
            writer: Box::new(NoopWriter),
            window_reading: Box::new(ScriptedDesktop::default()),
            display_reading: Box::new(ScriptedDesktop::default()),
            diagnostics: Box::new(TestDiagnostics::default()),
        },
        500,
    );
    managed.present(
        LogicalWindowId(1),
        DomainRect::new(0.0, 0.0, 400.0, 300.0),
        StandInContent::Snapshot(None),
    );
    let (mut host, world, _diagnostics) = host_with_state_and_config(
        LayoutConfig::default(),
        managed,
        Box::new(TestInteraction),
        Box::new(FakeStageManager::default()),
    );
    prepare_control_world(&world);

    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(close_control_center());

    assert_eq!(
        visibility.borrow().last().copied(),
        Some((WindowId(1), true)),
        "the wrapper must forward the fade-in, not fall into the trait default"
    );
    let presentation = presentations
        .borrow()
        .last()
        .cloned()
        .expect("hover presents the controls to the platform");
    assert_eq!(presentation.0, WindowId(1));
    assert_eq!(presentation.1.hovered, Some(StandInControl::Close));

    host.update_standin_control_hover(Point::new(700.0, 700.0));
    assert_eq!(
        visibility.borrow().last().copied(),
        Some((WindowId(1), false)),
        "leaving the stand-in must reach the platform and hide the cluster"
    );
}

#[test]
fn hovering_a_standin_reveals_the_cluster_and_leaving_hides_it() {
    let (mut host, _world, standins, _diagnostics) = control_host();
    host.refresh_standin_control_capabilities();

    host.update_standin_control_hover(close_control_center());

    assert_eq!(
        standins.control_visibility.borrow().last().copied(),
        Some((LogicalWindowId(1), true))
    );
    let presentation = standins
        .control_presentations
        .borrow()
        .last()
        .cloned()
        .expect("hover presents the controls");
    assert_eq!(presentation.0, LogicalWindowId(1));
    assert_eq!(
        presentation.1.controls,
        vec![
            StandInControlState {
                control: StandInControl::Close,
                enabled: true,
            },
            StandInControlState {
                control: StandInControl::Minimize,
                enabled: true,
            },
            StandInControlState {
                control: StandInControl::Fullscreen,
                enabled: true,
            },
        ],
        "all three wired controls draw enabled when the window supports them"
    );
    assert_eq!(presentation.1.hovered, Some(StandInControl::Close));

    host.update_standin_control_hover(Point::new(700.0, 700.0));
    assert_eq!(
        standins.control_visibility.borrow().last().copied(),
        Some((LogicalWindowId(1), false))
    );
}

#[test]
fn a_space_return_reuses_the_known_capabilities_instead_of_drawing_a_dead_cluster() {
    let (mut host, _world, standins, _diagnostics) = control_host();
    host.refresh_standin_control_capabilities();

    // Leaving and returning to the Space hides the cluster. The real window's
    // capabilities did not change with the Space, so the engine must not throw
    // away what it already read.
    host.on_system_event(SystemEvent::SpaceChanged);

    // The pointer reaches the re-presented stand-in before the next reconcile
    // boundary can read Accessibility again.
    host.update_standin_control_hover(close_control_center());

    let presentation = standins
        .control_presentations
        .borrow()
        .last()
        .cloned()
        .expect("the hovered cluster is presented");
    assert_eq!(presentation.0, LogicalWindowId(1));
    assert!(
        presentation.1.controls.iter().all(|state| state.enabled),
        "a stand-in whose capabilities were already read keeps its live cluster, got {:?}",
        presentation.1.controls
    );
}

#[test]
fn a_window_fact_keeps_the_last_known_cluster_until_the_next_read() {
    let (mut host, _world, standins, _diagnostics) = control_host();
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(close_control_center());

    // The window moved, so what was read for it is stale. The cluster keeps
    // drawing the last known state until the next boundary confirms it.
    host.on_window_fact(WindowFactChange::Moved(WindowId(1)));
    host.update_standin_control_hover(Point::new(700.0, 700.0));
    host.update_standin_control_hover(close_control_center());

    let presentation = standins
        .control_presentations
        .borrow()
        .last()
        .cloned()
        .expect("re-entering the stand-in presents the cluster");
    assert!(
        presentation.1.controls.iter().all(|state| state.enabled),
        "a stale entry is confirmed by the next reconcile, not drawn dead meanwhile: {:?}",
        presentation.1.controls
    );
}

#[test]
fn a_cluster_with_no_capability_read_yet_is_never_drawn_dead() {
    let (mut host, _world, standins, _diagnostics) = control_host();

    // No capability read has landed for this window yet.
    host.update_standin_control_hover(close_control_center());

    assert!(
        standins
            .control_presentations
            .borrow()
            .iter()
            .all(|(_, presentation)| presentation.controls.iter().all(|state| state.enabled)),
        "the cluster must wait for its capability read instead of drawing a row of dead buttons: {:?}",
        standins.control_presentations.borrow()
    );
    assert_eq!(
        standins.control_visibility.borrow().last().copied(),
        Some((LogicalWindowId(1), false)),
        "nothing is revealed until the window's capabilities are known"
    );
    assert!(
        host.scheduler
            .take_for_tick()
            .is_some_and(|mark| mark.contains(slat_engine::DirtyReason::StandinCapabilityPending)),
        "the hover asks the next reconcile boundary to take the read"
    );

    // The read lands and the same hover now reveals a live cluster.
    host.refresh_standin_control_capabilities();
    let presentation = standins
        .control_presentations
        .borrow()
        .last()
        .cloned()
        .expect("the read presents the cluster");
    assert!(presentation.1.controls.iter().all(|state| state.enabled));
    assert_eq!(
        standins.control_visibility.borrow().last().copied(),
        Some((LogicalWindowId(1), true))
    );
}

#[test]
fn hover_reveals_the_cluster_without_waiting_for_a_window_snapshot_generation() {
    let (mut host, world, standins, _diagnostics) = control_host();

    // The hovered stand-in has no capability read yet. The reconcile pass that
    // would take it is gated on a fresh AX snapshot generation, which is still
    // being captured; hovering must not wait for that capture to reveal the
    // cluster the user is already pointing at.
    world.borrow_mut().snapshot_pending = true;

    host.update_standin_control_hover(close_control_center());
    assert_eq!(
        standins.control_visibility.borrow().last().copied(),
        Some((LogicalWindowId(1), false)),
        "nothing is revealed before the window's capabilities are known"
    );

    host.on_tick();

    assert_eq!(
        standins.control_visibility.borrow().last().copied(),
        Some((LogicalWindowId(1), true)),
        "the hovered window takes its capability read at the engine-loop boundary, \
         so the reveal no longer waits for a snapshot-gated reconcile"
    );
    assert_eq!(
        world.borrow().control_capability_reads,
        1,
        "only the hovered stand-in is read on the pointer-driven boundary"
    );
}

#[test]
fn hovering_outside_the_pointer_space_keeps_the_cluster_hidden() {
    let (mut host, world, standins, _diagnostics) = control_host();
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(1), vec![SpaceId(8)]);
    host.refresh_standin_control_capabilities();

    host.update_standin_control_hover(close_control_center());

    assert!(
        standins.control_visibility.borrow().is_empty()
            || standins
                .control_visibility
                .borrow()
                .iter()
                .all(|(_, visible)| !visible),
        "a stand-in in another Space must not reveal controls"
    );
}

#[test]
fn clicking_the_red_light_dispatches_close_once_after_revealing_the_window() {
    let (mut host, world, standins, _diagnostics) = control_host();
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(close_control_center());

    assert!(host.begin_standin_control_press(close_control_center()));
    assert!(host.finish_standin_control_press(close_control_center()));

    assert_eq!(world.borrow().closed, vec![WindowId(1)]);
    assert_eq!(
        world.borrow().interactive_writes,
        1,
        "reveal-first places the real window"
    );
    assert_eq!(world.borrow().activated, vec![WindowId(1)]);
    assert_eq!(
        standins.control_visibility.borrow().last().copied(),
        Some((LogicalWindowId(1), false)),
        "the cluster hides as soon as the action is dispatched"
    );
}

#[test]
fn a_click_on_a_hidden_cluster_focuses_the_real_window() {
    let (mut host, world, _standins, _diagnostics) = control_host();
    host.refresh_standin_control_capabilities();

    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: slat_platform_api::legacy::KeyModifiers::default(),
        origin: PointerOrigin::Local,
        point: close_control_center(),
    });

    assert!(
        world.borrow().closed.is_empty(),
        "a click with no prior hover is not a control press"
    );
    assert_eq!(
        world.borrow().activated,
        vec![WindowId(1)],
        "it falls through to the existing stand-in focus path"
    );
}

#[test]
fn clicking_the_green_control_enters_fullscreen_once_after_revealing_the_window() {
    let (mut host, world, standins, _diagnostics) = control_host();
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(fullscreen_control_center());

    assert!(host.begin_standin_control_press(fullscreen_control_center()));
    assert!(host.finish_standin_control_press(fullscreen_control_center()));

    assert_eq!(
        world.borrow().fullscreen_attempts,
        vec![WindowId(1)],
        "the green control asks the real window to enter full screen exactly once"
    );
    assert_eq!(
        world.borrow().events.borrow().as_slice(),
        &["unpark:1", "write:1", "activate:1", "fullscreen:1"],
        "reveal-first: unpark the real window, activate it, then press"
    );
    assert_eq!(world.borrow().activated, vec![WindowId(1)]);
    assert_eq!(world.borrow().interactive_writes, 1);
    assert!(
        host.control_grace().contains(LogicalWindowId(1)),
        "the action holds layout writes for its window"
    );
    assert!(
        standins
            .presented
            .borrow()
            .contains_key(&LogicalWindowId(1)),
        "the stand-in stays presented until a fact dismisses it"
    );
    assert_eq!(
        standins.control_visibility.borrow().last().copied(),
        Some((LogicalWindowId(1), false)),
        "the cluster hides as soon as the action is dispatched"
    );
}
